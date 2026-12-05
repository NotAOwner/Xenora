// SPDX-License-Identifier: GPL-3.0-or-later

//! Partial Win32 thread-pool pools, callback environments, work/timer/wait
//! objects, cleanup groups and transient callback instances.
//!
//! Xenora models this as a synthetic cooperative queue: callbacks run on the
//! scheduler's guest thread at explicit threadpool waits or service wait/yield
//! boundaries. No host worker thread is created, callbacks do not run in
//! parallel, and pool priorities/limits are bounded metadata rather than
//! Windows scheduling fidelity. Timers use the guest clock. Wait objects poll
//! their target handle at cooperative boundaries; finite timeouts are fixed
//! when the wait is armed. This is enough for bounded import resolution and
//! callback sequencing, but it is not a Windows thread-pool implementation.

use super::events::{TICKS_PER_MILLI, WAIT_TIMEOUT};
use super::{ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, KERNEL32, ServicesState};
use crate::cpu::{CpuState, ExitReason};
use crate::imports::{
    CallbackStart, CallbackStep, CallbackTask, ImportRegistry, ServiceStatus, Win64Args,
};
use crate::memory::GuestMemory;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

const THREADPOOL_API: &str = "api-ms-win-core-threadpool-l1-1-0.dll";
const THREADPOOL_API_2: &str = "api-ms-win-core-threadpool-l1-2-0.dll";
const THREADPOOL_API_DOWNLEVEL: &str = "api-ms-win-downlevel-kernel32-l1-1-0.dll";
const MAX_POOLS: usize = 64;
const MAX_CLEANUP_GROUPS: usize = 64;
const MAX_OBJECTS: usize = 1024;
const MAX_SIMPLE_PENDING: usize = 1024;
const MAX_INSTANCES: usize = 1024;
const MAX_FINALIZERS: usize = 32;
const ENVIRON_SIZE: u32 = 72;
const ENVIRON_VERSION: u32 = 3;
const TP_CALLBACK_PRIORITY_NORMAL: u32 = 1;

#[derive(Clone, Copy, Debug, Default)]
struct Environment {
    pool: u64,
    cleanup_group: u64,
    cleanup_cancel: u64,
    priority: u32,
    long_function: bool,
}

#[derive(Clone, Copy, Debug)]
struct PoolObject {
    minimum: u32,
    maximum: u32,
    closed: bool,
}

#[derive(Clone, Copy, Debug)]
struct CleanupGroupObject {
    closed: bool,
}

#[derive(Clone, Copy, Debug)]
struct WorkObject {
    callback: u64,
    context: u64,
    pending: u64,
    running: u64,
    closed: bool,
    environment: Environment,
}

#[derive(Clone, Copy, Debug)]
struct TimerObject {
    callback: u64,
    context: u64,
    due: Option<u64>,
    period_ms: u32,
    pending: u32,
    running: u32,
    closed: bool,
    environment: Environment,
}

#[derive(Clone, Copy, Debug)]
struct WaitObject {
    callback: u64,
    context: u64,
    wait_handle: Option<u64>,
    timeout_ms: Option<u32>,
    timeout_deadline: Option<u64>,
    pending: u32,
    running: u32,
    closed: bool,
    environment: Environment,
}

#[derive(Clone, Copy, Debug)]
struct SimpleObject {
    callback: u64,
    context: u64,
    environment: Environment,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Finalizer {
    Event(u64),
    Mutex(u64),
    Semaphore(u64, u32),
    CriticalSection(u64),
    Library(u64),
}

#[derive(Debug)]
pub(crate) struct CallbackInstance {
    pub(crate) active: bool,
    pub(crate) finalizers: Vec<Finalizer>,
    pub(crate) may_run_long: bool,
    pub(crate) disassociated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InvocationKind {
    Work,
    Simple,
    Timer,
    Wait,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Invocation {
    pub(crate) kind: InvocationKind,
    pub(crate) object: u64,
    pub(crate) callback: u64,
    pub(crate) context: u64,
    pub(crate) wait_result: u32,
    pub(crate) long_function: bool,
}

#[derive(Default)]
pub(crate) struct ThreadpoolState {
    next_id: u64,
    pools: BTreeMap<u64, PoolObject>,
    cleanup_groups: BTreeMap<u64, CleanupGroupObject>,
    works: BTreeMap<u64, WorkObject>,
    queue: VecDeque<(u64, u64)>,
    simple_queue: VecDeque<SimpleObject>,
    timers: BTreeMap<u64, TimerObject>,
    timer_queue: VecDeque<u64>,
    waits: BTreeMap<u64, WaitObject>,
    wait_queue: VecDeque<u64>,
    next_instance: u64,
    pub(crate) instances: BTreeMap<u64, CallbackInstance>,
    module_catalog: super::modules::ModuleCatalog,
    trampolines: crate::imports::DynamicTrampolines,
}

impl ThreadpoolState {
    fn object_count(&self) -> usize {
        self.works.len() + self.timers.len() + self.waits.len()
    }

    fn create_work(
        &mut self,
        callback: u64,
        context: u64,
        environment: Environment,
    ) -> Option<u64> {
        if self.object_count() >= MAX_OBJECTS {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        self.next_id = id;
        self.works.insert(
            id,
            WorkObject {
                callback,
                context,
                pending: 0,
                running: 0,
                closed: false,
                environment,
            },
        );
        Some(id)
    }

    /// Add `count` submissions atomically. The queue stores a count beside
    /// the object instead of one node per submission, so a guest-sized bulk
    /// count cannot allocate proportional host storage. Overflow is checked
    /// before either the object or the queue changes.
    fn submit_work(&mut self, id: u64, count: u64) -> bool {
        if count == 0 {
            return self.works.contains_key(&id);
        }
        let Some(work) = self.works.get_mut(&id) else {
            return false;
        };
        let Some(pending) = work.pending.checked_add(count) else {
            return false;
        };
        if let Some((back_id, back_count)) = self.queue.back_mut()
            && *back_id == id
        {
            let Some(next) = back_count.checked_add(count) else {
                return false;
            };
            *back_count = next;
        } else {
            self.queue.push_back((id, count));
        }
        work.pending = pending;
        true
    }

    fn cancel_work_pending(&mut self, id: u64) {
        let Some(work) = self.works.get_mut(&id) else {
            return;
        };
        work.pending = 0;
        self.queue.retain(|(queued, _)| *queued != id);
        self.maybe_remove_work(id);
    }

    fn close_work(&mut self, id: u64) {
        let Some(work) = self.works.get_mut(&id) else {
            return;
        };
        work.closed = true;
        self.maybe_remove_work(id);
    }

    fn maybe_remove_work(&mut self, id: u64) {
        let remove = self
            .works
            .get(&id)
            .is_some_and(|work| work.closed && work.pending == 0 && work.running == 0);
        if remove {
            self.works.remove(&id);
        }
    }

    fn pop_work(&mut self, target: u64) -> Option<(u64, u64, u64, bool)> {
        let index = self.queue.iter().position(|(id, _)| *id == target)?;
        let (id, count) = *self.queue.get(index)?;
        if count == 1 {
            self.queue.remove(index);
        } else {
            self.queue[index].1 = count - 1;
        }
        let work = self.works.get_mut(&id)?;
        work.pending = work.pending.saturating_sub(1);
        work.running = work.running.saturating_add(1);
        Some((
            id,
            work.callback,
            work.context,
            work.environment.long_function,
        ))
    }

    fn finish_work(&mut self, id: u64) {
        let Some(work) = self.works.get_mut(&id) else {
            return;
        };
        work.running = work.running.saturating_sub(1);
        self.maybe_remove_work(id);
    }

    fn create_timer(
        &mut self,
        callback: u64,
        context: u64,
        environment: Environment,
    ) -> Option<u64> {
        if self.object_count() >= MAX_OBJECTS {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        self.next_id = id;
        self.timers.insert(
            id,
            TimerObject {
                callback,
                context,
                due: None,
                period_ms: 0,
                pending: 0,
                running: 0,
                closed: false,
                environment,
            },
        );
        Some(id)
    }

    fn set_timer(&mut self, id: u64, due: Option<u64>, period_ms: u32) -> bool {
        let Some(timer) = self.timers.get_mut(&id) else {
            return false;
        };
        timer.due = due;
        timer.period_ms = period_ms;
        timer.pending = 0;
        self.timer_queue.retain(|queued| *queued != id);
        if due.is_some() {
            timer.pending = 1;
            self.timer_queue.push_back(id);
        }
        self.maybe_remove_timer(id);
        true
    }

    fn cancel_timer_pending(&mut self, id: u64) {
        let Some(timer) = self.timers.get_mut(&id) else {
            return;
        };
        timer.pending = 0;
        timer.due = None;
        self.timer_queue.retain(|queued| *queued != id);
        self.maybe_remove_timer(id);
    }

    fn close_timer(&mut self, id: u64) {
        let Some(timer) = self.timers.get_mut(&id) else {
            return;
        };
        timer.closed = true;
        timer.due = None;
        timer.pending = 0;
        self.timer_queue.retain(|queued| *queued != id);
        self.maybe_remove_timer(id);
    }

    fn maybe_remove_timer(&mut self, id: u64) {
        let remove = self
            .timers
            .get(&id)
            .is_some_and(|timer| timer.closed && timer.pending == 0 && timer.running == 0);
        if remove {
            self.timers.remove(&id);
        }
    }

    fn any_timer_due(&self, target: u64, now: u64) -> Option<u64> {
        let timer = self.timers.get(&target)?;
        if timer.pending == 0 {
            return None;
        }
        Some(timer.due.unwrap_or(now).max(now))
    }

    fn pop_timer(&mut self, target: u64, now: u64) -> Option<(u64, u64, u64, bool)> {
        let index = self.timer_queue.iter().position(|id| {
            *id == target
                && self.timers.get(id).is_some_and(|timer| {
                    timer.pending > 0 && timer.due.is_some_and(|due| due <= now)
                })
        })?;
        let id = self.timer_queue.remove(index)?;
        let timer = self.timers.get_mut(&id)?;
        timer.pending = 0;
        timer.running = timer.running.saturating_add(1);
        Some((
            id,
            timer.callback,
            timer.context,
            timer.environment.long_function,
        ))
    }

    fn finish_timer(&mut self, id: u64, now: u64) {
        let Some(timer) = self.timers.get_mut(&id) else {
            return;
        };
        timer.running = timer.running.saturating_sub(1);
        if !timer.closed && timer.period_ms > 0 && timer.due.is_some() {
            let period_ticks = u64::from(timer.period_ms).saturating_mul(TICKS_PER_MILLI);
            let next_due = now.saturating_add(period_ticks.max(1));
            timer.due = Some(next_due);
            timer.pending = 1;
            self.timer_queue.push_back(id);
        } else if timer.pending == 0 {
            timer.due = None;
            self.maybe_remove_timer(id);
        }
    }

    fn create_wait(
        &mut self,
        callback: u64,
        context: u64,
        environment: Environment,
    ) -> Option<u64> {
        if self.object_count() >= MAX_OBJECTS {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        self.next_id = id;
        self.waits.insert(
            id,
            WaitObject {
                callback,
                context,
                wait_handle: None,
                timeout_ms: None,
                timeout_deadline: None,
                pending: 0,
                running: 0,
                closed: false,
                environment,
            },
        );
        Some(id)
    }

    fn set_wait(&mut self, id: u64, handle: u64, timeout_ms: Option<u32>, now: u64) -> bool {
        let Some(wait) = self.waits.get_mut(&id) else {
            return false;
        };
        wait.wait_handle = if handle == 0 { None } else { Some(handle) };
        wait.timeout_ms = timeout_ms;
        wait.timeout_deadline = match timeout_ms.unwrap_or(super::events::INFINITE) {
            super::events::INFINITE => None,
            0 => Some(now),
            ms => Some(now.saturating_add(u64::from(ms).saturating_mul(TICKS_PER_MILLI))),
        };
        wait.pending = 0;
        self.wait_queue.retain(|queued| *queued != id);
        if handle != 0 {
            wait.pending = 1;
            self.wait_queue.push_back(id);
        }
        self.maybe_remove_wait(id);
        true
    }

    fn cancel_wait_pending(&mut self, id: u64) {
        let Some(wait) = self.waits.get_mut(&id) else {
            return;
        };
        wait.pending = 0;
        wait.wait_handle = None;
        self.wait_queue.retain(|queued| *queued != id);
        self.maybe_remove_wait(id);
    }

    fn close_wait(&mut self, id: u64) {
        let Some(wait) = self.waits.get_mut(&id) else {
            return;
        };
        wait.closed = true;
        wait.pending = 0;
        wait.wait_handle = None;
        self.wait_queue.retain(|queued| *queued != id);
        self.maybe_remove_wait(id);
    }

    fn maybe_remove_wait(&mut self, id: u64) {
        let remove = self
            .waits
            .get(&id)
            .is_some_and(|wait| wait.closed && wait.pending == 0 && wait.running == 0);
        if remove {
            self.waits.remove(&id);
        }
    }

    fn pop_wait_ready(
        &mut self,
        target: u64,
        state: &ServicesState,
        teb: u64,
        now: u64,
    ) -> Option<(u64, u64, u64, u32, bool)> {
        let index = self.wait_queue.iter().position(|id| *id == target)?;
        let id = *self.wait_queue.get(index)?;
        let wait = *self.waits.get(&id)?;
        if wait.pending == 0 {
            return None;
        }
        let handle = wait.wait_handle?;
        let result = super::events::wait_for_objects(state, teb, &[handle], false, 0).ok()?;
        let wait_result = if result == 0 {
            0
        } else if result == WAIT_TIMEOUT
            && wait
                .timeout_deadline
                .is_some_and(|deadline| deadline <= now)
        {
            WAIT_TIMEOUT
        } else {
            return None;
        };
        self.wait_queue.remove(index);
        let wait_mut = self.waits.get_mut(&id)?;
        wait_mut.pending = 0;
        wait_mut.running = wait_mut.running.saturating_add(1);
        Some((
            id,
            wait_mut.callback,
            wait_mut.context,
            wait_result as u32,
            wait_mut.environment.long_function,
        ))
    }

    fn wait_deadline(&self, target: u64, now: u64) -> Option<u64> {
        let wait = self.waits.get(&target)?;
        if wait.pending == 0 || wait.wait_handle.is_none() {
            return None;
        }
        let _ = now;
        wait.timeout_deadline
    }

    fn finish_wait(&mut self, id: u64) {
        let Some(wait) = self.waits.get_mut(&id) else {
            return;
        };
        wait.running = wait.running.saturating_sub(1);
        wait.wait_handle = None;
        wait.timeout_ms = None;
        wait.timeout_deadline = None;
        self.maybe_remove_wait(id);
    }

    fn create_pool(&mut self) -> Option<u64> {
        if self.pools.len() >= MAX_POOLS {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        self.next_id = id;
        self.pools.insert(
            id,
            PoolObject {
                minimum: 0,
                maximum: 1,
                closed: false,
            },
        );
        Some(id)
    }

    fn create_cleanup_group(&mut self) -> Option<u64> {
        if self.cleanup_groups.len() >= MAX_CLEANUP_GROUPS {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        self.next_id = id;
        self.cleanup_groups
            .insert(id, CleanupGroupObject { closed: false });
        Some(id)
    }

    fn queue_simple(&mut self, callback: u64, context: u64, environment: Environment) -> bool {
        if callback == 0 || self.simple_queue.len() >= MAX_SIMPLE_PENDING {
            return false;
        }
        self.simple_queue.push_back(SimpleObject {
            callback,
            context,
            environment,
        });
        true
    }

    fn pop_first_work(&mut self) -> Option<Invocation> {
        let index = self
            .queue
            .iter()
            .enumerate()
            .min_by_key(|(_, (id, _))| {
                self.works
                    .get(id)
                    .map_or(TP_CALLBACK_PRIORITY_NORMAL, |work| {
                        work.environment.priority
                    })
            })
            .map(|(index, _)| index)?;
        let (id, count) = *self.queue.get(index)?;
        if count == 1 {
            self.queue.remove(index);
        } else {
            self.queue[index].1 = count - 1;
        }
        let work = self.works.get_mut(&id)?;
        work.pending = work.pending.saturating_sub(1);
        work.running = work.running.saturating_add(1);
        Some(Invocation {
            kind: InvocationKind::Work,
            object: id,
            callback: work.callback,
            context: work.context,
            wait_result: 0,
            long_function: work.environment.long_function,
        })
    }

    fn pop_first_timer(&mut self, now: u64) -> Option<Invocation> {
        let index = self
            .timer_queue
            .iter()
            .enumerate()
            .filter(|(_, id)| {
                self.timers.get(id).is_some_and(|timer| {
                    timer.pending > 0 && timer.due.is_some_and(|due| due <= now)
                })
            })
            .min_by_key(|(_, id)| {
                self.timers
                    .get(id)
                    .map_or(TP_CALLBACK_PRIORITY_NORMAL, |timer| {
                        timer.environment.priority
                    })
            })
            .map(|(index, _)| index)?;
        let id = self.timer_queue.remove(index)?;
        let timer = self.timers.get_mut(&id)?;
        timer.pending = 0;
        timer.running = timer.running.saturating_add(1);
        Some(Invocation {
            kind: InvocationKind::Timer,
            object: id,
            callback: timer.callback,
            context: timer.context,
            wait_result: 0,
            long_function: timer.environment.long_function,
        })
    }

    fn pop_first_wait(&mut self, state: &ServicesState, teb: u64, now: u64) -> Option<Invocation> {
        for index in 0..self.wait_queue.len() {
            let id = *self.wait_queue.get(index)?;
            let wait = *self.waits.get(&id)?;
            if wait.pending == 0 {
                continue;
            }
            let Some(handle) = wait.wait_handle else {
                continue;
            };
            let result = super::events::wait_for_objects(state, teb, &[handle], false, 0).ok()?;
            let wait_result = if result == 0 {
                0
            } else if result == WAIT_TIMEOUT
                && wait
                    .timeout_deadline
                    .is_some_and(|deadline| deadline <= now)
            {
                WAIT_TIMEOUT
            } else {
                continue;
            };
            self.wait_queue.remove(index);
            let wait_mut = self.waits.get_mut(&id)?;
            wait_mut.pending = 0;
            wait_mut.running = wait_mut.running.saturating_add(1);
            return Some(Invocation {
                kind: InvocationKind::Wait,
                object: id,
                callback: wait_mut.callback,
                context: wait_mut.context,
                wait_result: wait_result as u32,
                long_function: wait_mut.environment.long_function,
            });
        }
        None
    }

    /// Earliest timer deadline that can make callbacks ready while every
    /// thread is otherwise asleep. The cooperative scheduler includes this in
    /// its idle wake set so a finite object wait does not skip a matured timer.
    pub(crate) fn next_deadline(&self) -> Option<u64> {
        let timer = self
            .timer_queue
            .iter()
            .filter_map(|id| self.timers.get(id))
            .filter(|timer| timer.pending > 0)
            .filter_map(|timer| timer.due)
            .min();
        let wait = self
            .wait_queue
            .iter()
            .filter_map(|id| self.waits.get(id))
            .filter(|wait| wait.pending > 0)
            .filter_map(|wait| wait.timeout_deadline)
            .min();
        timer.into_iter().chain(wait).min()
    }

    /// Pop one globally ready callback. The order is deterministic: simple
    /// submissions, work FIFO, due timers, then signaled waits. Timers and
    /// waits whose deadline has not arrived stay queued for later scheduler
    /// turns.
    pub(crate) fn pop_ready(
        &mut self,
        state: &ServicesState,
        teb: u64,
        now: u64,
    ) -> Option<Invocation> {
        let simple_index = self
            .simple_queue
            .iter()
            .enumerate()
            .min_by_key(|(_, simple)| simple.environment.priority)
            .map(|(index, _)| index);
        if let Some(simple) = simple_index.and_then(|index| self.simple_queue.remove(index)) {
            return Some(Invocation {
                kind: InvocationKind::Simple,
                object: 0,
                callback: simple.callback,
                context: simple.context,
                wait_result: 0,
                long_function: simple.environment.long_function,
            });
        }
        self.pop_first_work()
            .or_else(|| self.pop_first_timer(now))
            .or_else(|| self.pop_first_wait(state, teb, now))
    }

    pub(crate) fn begin_instance(&mut self, may_run_long: bool) -> Option<u64> {
        if self.instances.len() >= MAX_INSTANCES {
            return None;
        }
        let id = self.next_instance.checked_add(1)?;
        self.next_instance = id;
        self.instances.insert(
            id,
            CallbackInstance {
                active: true,
                finalizers: Vec::new(),
                may_run_long,
                disassociated: false,
            },
        );
        Some(id)
    }

    pub(crate) fn finish_instance(&mut self, instance: u64) -> Vec<Finalizer> {
        let Some(mut instance) = self.instances.remove(&instance) else {
            return Vec::new();
        };
        instance.active = false;
        instance.finalizers
    }

    fn finish_invocation(&mut self, invocation: Invocation, now: u64) {
        match invocation.kind {
            InvocationKind::Work => self.finish_work(invocation.object),
            InvocationKind::Timer => self.finish_timer(invocation.object, now),
            InvocationKind::Wait => self.finish_wait(invocation.object),
            InvocationKind::Simple => {}
        }
    }

    /// Cancel pending members of one cleanup group. Each returned tuple is
    /// `(cancel callback, object context)` in deterministic object order.
    fn cancel_cleanup_group(&mut self, group: u64) -> Vec<(u64, u64)> {
        let mut cancelled = Vec::new();
        let work_ids: Vec<u64> = self
            .works
            .iter()
            .filter_map(|(&id, work)| {
                (work.environment.cleanup_group == group && work.pending > 0).then_some(id)
            })
            .collect();
        for id in work_ids {
            if let Some(work) = self.works.get(&id) {
                cancelled.push((work.environment.cleanup_cancel, work.context));
            }
            self.cancel_work_pending(id);
        }
        let timer_ids: Vec<u64> = self
            .timers
            .iter()
            .filter_map(|(&id, timer)| {
                (timer.environment.cleanup_group == group && timer.pending > 0).then_some(id)
            })
            .collect();
        for id in timer_ids {
            if let Some(timer) = self.timers.get(&id) {
                cancelled.push((timer.environment.cleanup_cancel, timer.context));
            }
            self.cancel_timer_pending(id);
        }
        let wait_ids: Vec<u64> = self
            .waits
            .iter()
            .filter_map(|(&id, wait)| {
                (wait.environment.cleanup_group == group && wait.pending > 0).then_some(id)
            })
            .collect();
        for id in wait_ids {
            if let Some(wait) = self.waits.get(&id) {
                cancelled.push((wait.environment.cleanup_cancel, wait.context));
            }
            self.cancel_wait_pending(id);
        }
        self.simple_queue.retain(|simple| {
            if simple.environment.cleanup_group == group {
                cancelled.push((simple.environment.cleanup_cancel, simple.context));
                false
            } else {
                true
            }
        });
        cancelled.retain(|(callback, _)| *callback != 0);
        self.detach_cleanup_group(group);
        cancelled
    }

    fn detach_cleanup_group(&mut self, group: u64) {
        for work in self.works.values_mut() {
            if work.environment.cleanup_group == group {
                work.environment.cleanup_group = 0;
                work.environment.cleanup_cancel = 0;
            }
        }
        for timer in self.timers.values_mut() {
            if timer.environment.cleanup_group == group {
                timer.environment.cleanup_group = 0;
                timer.environment.cleanup_cancel = 0;
            }
        }
        for wait in self.waits.values_mut() {
            if wait.environment.cleanup_group == group {
                wait.environment.cleanup_group = 0;
                wait.environment.cleanup_cancel = 0;
            }
        }
    }

    fn module_tools(
        &self,
    ) -> (
        super::modules::ModuleCatalog,
        crate::imports::DynamicTrampolines,
    ) {
        (self.module_catalog.clone(), self.trampolines.clone())
    }
}

#[derive(Debug)]
enum EnvironmentRead {
    Invalid,
    Memory(crate::memory::MemoryError),
}

/// Read the public x64 `TP_CALLBACK_ENVIRON_V3` layout. The union at offset
/// 56 is eight-byte aligned on Win64; `CallbackPriority` is at 64 and `Size`
/// at 68, for a total size of 72.
fn read_environment_memory(
    memory: &GuestMemory,
    pcbe: u64,
) -> Result<Environment, EnvironmentRead> {
    if pcbe == 0 {
        return Ok(Environment::default());
    }
    let read32 = |offset| memory.read_u32(pcbe + offset);
    let read64 = |offset| memory.read_u64(pcbe + offset);
    let version = read32(0);
    let size = read32(68);
    let (version, size) = match (version, size) {
        (Ok(version), Ok(size)) => (version, size),
        (Err(error), _) | (_, Err(error)) => return Err(EnvironmentRead::Memory(error)),
    };
    if version != ENVIRON_VERSION || size != ENVIRON_SIZE {
        return Err(EnvironmentRead::Invalid);
    }
    let values: Result<Vec<u64>, _> = [8, 16, 24].map(read64).into_iter().collect();
    let values = values.map_err(EnvironmentRead::Memory)?;
    let flags = read32(56).map_err(EnvironmentRead::Memory)?;
    let priority = read32(64).map_err(EnvironmentRead::Memory)?;
    if priority > 2 {
        return Err(EnvironmentRead::Invalid);
    }
    Ok(Environment {
        pool: values[0],
        cleanup_group: values[1],
        cleanup_cancel: values[2],
        priority,
        long_function: flags & 1 != 0,
    })
}

fn validate_environment(tp: &ThreadpoolState, environment: &Environment) -> bool {
    (environment.pool == 0
        || tp
            .pools
            .get(&environment.pool)
            .is_some_and(|pool| !pool.closed))
        && (environment.cleanup_group == 0
            || tp
                .cleanup_groups
                .get(&environment.cleanup_group)
                .is_some_and(|group| !group.closed))
}

/// Whether any object or one-shot submission still belongs to `group` and has
/// pending or running callback work. The environment is copied at object
/// creation, matching the Win32 cleanup-group membership rule.
fn cleanup_group_busy(tp: &ThreadpoolState, group: u64) -> bool {
    tp.simple_queue
        .iter()
        .any(|simple| simple.environment.cleanup_group == group)
        || tp.works.values().any(|work| {
            work.environment.cleanup_group == group && (work.pending > 0 || work.running > 0)
        })
        || tp.timers.values().any(|timer| {
            timer.environment.cleanup_group == group && (timer.pending > 0 || timer.running > 0)
        })
        || tp.waits.values().any(|wait| {
            wait.environment.cleanup_group == group && (wait.pending > 0 || wait.running > 0)
        })
}

fn read_environment(
    memory: &GuestMemory,
    pcbe: u64,
) -> Result<Result<Environment, u32>, ExitReason> {
    match read_environment_memory(memory, pcbe) {
        Ok(environment) => Ok(Ok(environment)),
        Err(EnvironmentRead::Invalid) => Ok(Err(ERROR_INVALID_PARAMETER)),
        Err(EnvironmentRead::Memory(error)) => Err(ExitReason::MemoryFault(error)),
    }
}

fn read_filetime_due(
    state: &ServicesState,
    memory: &GuestMemory,
    pft: u64,
) -> Result<Option<u64>, ExitReason> {
    if pft == 0 {
        return Ok(None);
    }
    let raw = memory.read_u64(pft).map_err(ExitReason::MemoryFault)? as i64;
    let now_perf = state.clock.performance_count();
    if raw > 0 {
        let now_ft = state.clock.now_filetime() as i64;
        let delta = (raw - now_ft).max(0) as u64;
        Ok(Some(now_perf.saturating_add(delta)))
    } else if raw == 0 {
        Ok(Some(now_perf))
    } else {
        let delta = (-raw) as u64;
        Ok(Some(now_perf.saturating_add(delta)))
    }
}

#[derive(Clone, Copy, Debug)]
enum Drain {
    Any,
    Work(u64),
    Timer(u64),
    Wait(u64),
}

fn work_invocation((id, callback, context, long_function): (u64, u64, u64, bool)) -> Invocation {
    Invocation {
        kind: InvocationKind::Work,
        object: id,
        callback,
        context,
        wait_result: 0,
        long_function,
    }
}

fn timer_invocation((id, callback, context, long_function): (u64, u64, u64, bool)) -> Invocation {
    Invocation {
        kind: InvocationKind::Timer,
        object: id,
        callback,
        context,
        wait_result: 0,
        long_function,
    }
}

fn wait_invocation(
    (id, callback, context, wait_result, long_function): (u64, u64, u64, u32, bool),
) -> Invocation {
    Invocation {
        kind: InvocationKind::Wait,
        object: id,
        callback,
        context,
        wait_result,
        long_function,
    }
}

fn pop_drain(state: &Arc<ServicesState>, drain: Drain, teb: u64) -> Option<Invocation> {
    let now = state.clock.performance_count();
    let mut tp = state.threadpool().lock().expect("threadpool state");
    match drain {
        Drain::Any => tp.pop_ready(state, teb, now),
        Drain::Work(work) => tp.pop_work(work).map(work_invocation),
        Drain::Timer(timer) => tp.pop_timer(timer, now).map(timer_invocation),
        Drain::Wait(wait) => tp
            .pop_wait_ready(wait, state, teb, now)
            .map(wait_invocation),
    }
}

fn invocation_args(instance: u64, invocation: Invocation) -> [u64; 4] {
    [
        instance,
        invocation.context,
        invocation.object,
        u64::from(invocation.wait_result),
    ]
}

fn start_invocation(
    state: &Arc<ServicesState>,
    drain: Drain,
    invocation: Invocation,
) -> Result<CallbackStart, ExitReason> {
    start_invocation_with_finish(state, drain, invocation, None)
}

fn start_invocation_with_finish(
    state: &Arc<ServicesState>,
    drain: Drain,
    invocation: Invocation,
    finish_group: Option<u64>,
) -> Result<CallbackStart, ExitReason> {
    let instance = {
        let mut tp = state.threadpool().lock().expect("threadpool state");
        tp.begin_instance(invocation.long_function)
    };
    let Some(instance) = instance else {
        let now = state.clock.performance_count();
        let mut tp = state.threadpool().lock().expect("threadpool state");
        tp.finish_invocation(invocation, now);
        return Ok(CallbackStart::Return(0));
    };
    let args = invocation_args(instance, invocation);
    Ok(CallbackStart::Call {
        task: Box::new(PumpTask {
            state: Arc::clone(state),
            drain,
            active: Some((invocation, instance)),
            finishing: None,
            finalizers: VecDeque::new(),
            nested: None,
            finish_group,
        }),
        entry: invocation.callback,
        args,
    })
}

/// One threadpool callback chain. Besides finishing object accounting, it owns
/// the transient callback instance, runs its return finalizers in registration
/// order and composes the runtime-unload task when `FreeLibrary` is such a
/// finalizer.
struct PumpTask {
    state: Arc<ServicesState>,
    drain: Drain,
    active: Option<(Invocation, u64)>,
    finishing: Option<Invocation>,
    finalizers: VecDeque<Finalizer>,
    nested: Option<Box<dyn CallbackTask>>,
    finish_group: Option<u64>,
}

impl PumpTask {
    fn start_finalizer(
        &mut self,
        finalizer: Finalizer,
        teb: u64,
        memory: &mut GuestMemory,
    ) -> Result<Option<(u64, [u64; 4])>, ExitReason> {
        match finalizer {
            Finalizer::Event(handle) => {
                let _ = super::events::set_or_reset_event_typed(&self.state, teb, handle, true)?;
                Ok(None)
            }
            Finalizer::Mutex(handle) => {
                let _ = super::events::release_mutex_typed(&self.state, teb, handle)?;
                Ok(None)
            }
            Finalizer::Semaphore(handle, count) => {
                let _ = super::events::release_semaphore_typed(
                    &self.state,
                    memory,
                    teb,
                    handle,
                    count as i32,
                    0,
                )?;
                Ok(None)
            }
            Finalizer::CriticalSection(section) => {
                super::synch::leave_critical_section(&self.state, memory, teb, section)?;
                Ok(None)
            }
            Finalizer::Library(module) => {
                let (catalog, trampolines) = {
                    let tp = self.state.threadpool().lock().expect("threadpool state");
                    tp.module_tools()
                };
                if catalog.get().is_none() {
                    return Ok(None);
                }
                match super::modules::start_free_library(
                    catalog,
                    trampolines,
                    &self.state,
                    module,
                    teb,
                    memory,
                )? {
                    CallbackStart::Return(_) => Ok(None),
                    CallbackStart::Call { task, entry, args } => {
                        self.nested = Some(task);
                        Ok(Some((entry, args)))
                    }
                }
            }
        }
    }

    fn finish_active(&mut self) {
        if let Some((invocation, instance)) = self.active.take() {
            let finalizers = {
                let mut tp = self.state.threadpool().lock().expect("threadpool state");
                tp.finish_instance(instance)
            };
            self.finalizers.extend(finalizers);
            self.finishing = Some(invocation);
        }
    }

    fn finish_invocation(&mut self) {
        if let Some(invocation) = self.finishing.take() {
            let now = self.state.clock.performance_count();
            let mut tp = self.state.threadpool().lock().expect("threadpool state");
            tp.finish_invocation(invocation, now);
        }
    }

    /// A non-cancelling close-members call drains ready work until its group
    /// is idle, then detaches the group from the objects. Other already-ready
    /// callbacks may be interleaved by the cooperative pump, just as a host
    /// thread pool may run unrelated work while close-members waits.
    fn finish_group_if_idle(&mut self) -> bool {
        let Some(group) = self.finish_group else {
            return false;
        };
        let mut tp = self.state.threadpool().lock().expect("threadpool state");
        if cleanup_group_busy(&tp, group) {
            return false;
        }
        tp.detach_cleanup_group(group);
        self.finish_group = None;
        true
    }
}

impl CallbackTask for PumpTask {
    fn resume(
        &mut self,
        result: u64,
        teb: u64,
        memory: &mut GuestMemory,
    ) -> Result<CallbackStep, ExitReason> {
        let mut result = result;
        loop {
            if let Some(mut nested) = self.nested.take() {
                match nested.resume(result, teb, memory)? {
                    CallbackStep::Call { entry, args } => {
                        self.nested = Some(nested);
                        return Ok(CallbackStep::Call { entry, args });
                    }
                    CallbackStep::Return(_) => {
                        result = 0;
                        continue;
                    }
                }
            }
            self.finish_active();
            if let Some(finalizer) = self.finalizers.pop_front() {
                if let Some((entry, args)) = self.start_finalizer(finalizer, teb, memory)? {
                    return Ok(CallbackStep::Call { entry, args });
                }
                continue;
            }
            self.finish_invocation();
            if self.finish_group_if_idle() {
                return Ok(CallbackStep::Return(0));
            }
            let Some(next) = pop_drain(&self.state, self.drain, teb) else {
                return Ok(CallbackStep::Return(0));
            };
            let instance = {
                let mut tp = self.state.threadpool().lock().expect("threadpool state");
                tp.begin_instance(next.long_function)
            };
            let Some(instance) = instance else {
                let now = self.state.clock.performance_count();
                let mut tp = self.state.threadpool().lock().expect("threadpool state");
                tp.finish_invocation(next, now);
                continue;
            };
            let args = invocation_args(instance, next);
            self.active = Some((next, instance));
            return Ok(CallbackStep::Call {
                entry: next.callback,
                args,
            });
        }
    }
}

fn start_work_wait(
    state: &Arc<ServicesState>,
    args: &Win64Args,
) -> Result<CallbackStart, ExitReason> {
    let work = args.rcx;
    let cancel = args.rdx != 0;
    if work == 0 {
        return Ok(CallbackStart::Return(0));
    }
    let mut tp = state.threadpool().lock().expect("threadpool state");
    if !tp.works.contains_key(&work) {
        return Ok(CallbackStart::Return(0));
    }
    if cancel {
        tp.cancel_work_pending(work);
    }
    let Some(next) = tp.pop_work(work).map(work_invocation) else {
        return Ok(CallbackStart::Return(0));
    };
    drop(tp);
    start_invocation(state, Drain::Work(work), next)
}

fn start_timer_wait(
    state: &Arc<ServicesState>,
    args: &Win64Args,
    teb: u64,
) -> Result<CallbackStart, ExitReason> {
    let timer = args.rcx;
    let cancel = args.rdx != 0;
    if timer == 0 {
        return Ok(CallbackStart::Return(0));
    }
    let now = state.clock.performance_count();
    let mut tp = state.threadpool().lock().expect("threadpool state");
    if !tp.timers.contains_key(&timer) {
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .remove(&teb);
        return Ok(CallbackStart::Return(0));
    }
    if cancel {
        tp.cancel_timer_pending(timer);
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .remove(&teb);
        return Ok(CallbackStart::Return(0));
    }
    if let Some(next) = tp.pop_timer(timer, now).map(timer_invocation) {
        drop(tp);
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .remove(&teb);
        return start_invocation(state, Drain::Timer(timer), next);
    }
    let deadline = tp.any_timer_due(timer, now);
    drop(tp);
    if let Some(deadline) = deadline {
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .insert(
                teb,
                super::threads::Pending::Threadpool {
                    deadline: Some(deadline),
                },
            );
        return Err(ExitReason::GuestBlocked);
    }
    state
        .threads
        .lock()
        .expect("guest thread table")
        .waits
        .remove(&teb);
    Ok(CallbackStart::Return(0))
}

fn start_wait_wait(
    state: &Arc<ServicesState>,
    args: &Win64Args,
    teb: u64,
) -> Result<CallbackStart, ExitReason> {
    let wait = args.rcx;
    let cancel = args.rdx != 0;
    if wait == 0 {
        return Ok(CallbackStart::Return(0));
    }
    let mut tp = state.threadpool().lock().expect("threadpool state");
    if !tp.waits.contains_key(&wait) {
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .remove(&teb);
        return Ok(CallbackStart::Return(0));
    }
    if cancel {
        tp.cancel_wait_pending(wait);
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .remove(&teb);
        return Ok(CallbackStart::Return(0));
    }
    let now = state.clock.performance_count();
    if let Some(next) = tp
        .pop_wait_ready(wait, state, teb, now)
        .map(wait_invocation)
    {
        drop(tp);
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .remove(&teb);
        return start_invocation(state, Drain::Wait(wait), next);
    }
    let deadline = tp.wait_deadline(wait, now);
    let has_pending = tp.waits.get(&wait).is_some_and(|w| w.pending > 0);
    drop(tp);
    if has_pending {
        let poll_deadline = deadline.or_else(|| Some(now.saturating_add(TICKS_PER_MILLI)));
        state
            .threads
            .lock()
            .expect("guest thread table")
            .waits
            .insert(
                teb,
                super::threads::Pending::Threadpool {
                    deadline: poll_deadline,
                },
            );
        return Err(ExitReason::GuestBlocked);
    }
    state
        .threads
        .lock()
        .expect("guest thread table")
        .waits
        .remove(&teb);
    Ok(CallbackStart::Return(0))
}

/// Inject one globally ready threadpool callback at a scheduler service/yield
/// boundary. The registry helper restores the complete pre-injection CPU state
/// when the chain finishes, so a blocked wait resumes as a retry rather than
/// being completed early.
pub(crate) fn inject_ready(
    state: &Arc<ServicesState>,
    registry: &ImportRegistry,
    cpu: &mut CpuState,
    memory: &mut GuestMemory,
) -> Result<bool, ExitReason> {
    let Some(next) = pop_drain(state, Drain::Any, cpu.gs_base) else {
        return Ok(false);
    };
    match start_invocation(state, Drain::Any, next)? {
        CallbackStart::Return(_) => Ok(false),
        CallbackStart::Call { task, entry, args } => {
            registry.inject_task_callback(cpu, memory, task, entry, args)?;
            Ok(true)
        }
    }
}

struct CleanupTask {
    calls: VecDeque<(u64, u64)>,
    cleanup_context: u64,
}

impl CallbackTask for CleanupTask {
    fn resume(
        &mut self,
        _result: u64,
        _teb: u64,
        _memory: &mut GuestMemory,
    ) -> Result<CallbackStep, ExitReason> {
        let Some((callback, object_context)) = self.calls.pop_front() else {
            return Ok(CallbackStep::Return(0));
        };
        Ok(CallbackStep::Call {
            entry: callback,
            args: [object_context, self.cleanup_context, 0, 0],
        })
    }
}

fn start_close_cleanup_group_members(
    state: &Arc<ServicesState>,
    args: &Win64Args,
    teb: u64,
) -> Result<CallbackStart, ExitReason> {
    let group = args.rcx;
    let cancel = args.rdx != 0;
    let cleanup_context = args.r8;
    if group == 0 {
        return Ok(CallbackStart::Return(0));
    }
    let calls = {
        let mut tp = state.threadpool().lock().expect("threadpool state");
        if !tp.cleanup_groups.contains_key(&group) {
            Vec::new()
        } else if cancel {
            tp.cancel_cleanup_group(group)
        } else {
            // Keep membership intact until the drain completes; otherwise
            // cleanup_group_busy would correctly report an already-detached,
            // empty group and the pending callbacks would never run.
            Vec::new()
        }
    };
    if cancel {
        let mut calls: VecDeque<(u64, u64)> = calls.into();
        if let Some((callback, object_context)) = calls.pop_front() {
            return Ok(CallbackStart::Call {
                task: Box::new(CleanupTask {
                    calls,
                    cleanup_context,
                }),
                entry: callback,
                args: [object_context, cleanup_context, 0, 0],
            });
        }
        return Ok(CallbackStart::Return(0));
    }

    // Non-cancelling close-members waits for the group's queued callbacks to
    // complete. Xenora cannot conjure a host worker thread, so it drives the
    // same cooperative pump used by explicit threadpool waits and scheduler
    // injection, then detaches the group when the last member finishes.
    let busy = {
        let tp = state.threadpool().lock().expect("threadpool state");
        cleanup_group_busy(&tp, group)
    };
    if !busy {
        let mut tp = state.threadpool().lock().expect("threadpool state");
        tp.detach_cleanup_group(group);
        return Ok(CallbackStart::Return(0));
    }
    let Some(next) = pop_drain(state, Drain::Any, teb) else {
        return Ok(CallbackStart::Return(0));
    };
    start_invocation_with_finish(state, Drain::Any, next, Some(group))
}

/// `__std_create_threadpool_work`: exact forwarding to the Win32 work-object
/// state. The callback environment is accepted and ignored under Xenora's
/// existing partial scheduler model.
pub(super) fn std_create_threadpool_work(
    state: &ServicesState,
    memory: &GuestMemory,
    teb: u64,
    callback: u64,
    context: u64,
    pcbe: u64,
) -> Result<u64, ExitReason> {
    if callback == 0 {
        return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
    }
    let environment = match read_environment(memory, pcbe)? {
        Ok(environment) => environment,
        Err(code) => return state.fail(teb, code, 0),
    };
    let mut tp = state.threadpool().lock().expect("threadpool state");
    if !validate_environment(&tp, &environment) {
        return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
    }
    let Some(id) = tp.create_work(callback, context, environment) else {
        return state.fail(teb, ERROR_NOT_ENOUGH_MEMORY, 0);
    };
    Ok(id)
}

/// `__std_submit_threadpool_work`: queue one callback through the shared
/// work-object state.
pub(super) fn std_submit_threadpool_work(
    state: &ServicesState,
    teb: u64,
    work: u64,
) -> Result<(), ExitReason> {
    let mut tp = state.threadpool().lock().expect("threadpool state");
    if work == 0 || !tp.submit_work(work, 1) {
        state.fail(teb, ERROR_INVALID_PARAMETER, ())?;
    }
    Ok(())
}

/// `__std_bulk_submit_threadpool_work`: queue a guest-sized submission count
/// as one counted queue node. Overflow refuses the whole bulk operation before
/// any queued work changes.
pub(super) fn std_bulk_submit_threadpool_work(
    state: &ServicesState,
    teb: u64,
    work: u64,
    count: u64,
) -> Result<(), ExitReason> {
    let mut tp = state.threadpool().lock().expect("threadpool state");
    if work == 0 || !tp.submit_work(work, count) {
        state.fail(teb, ERROR_INVALID_PARAMETER, ())?;
    }
    Ok(())
}

/// `__std_close_threadpool_work`: close through the shared work-object state.
pub(super) fn std_close_threadpool_work(
    state: &ServicesState,
    teb: u64,
    work: u64,
) -> Result<(), ExitReason> {
    let mut tp = state.threadpool().lock().expect("threadpool state");
    if work == 0 || !tp.works.contains_key(&work) {
        state.fail(teb, ERROR_INVALID_PARAMETER, ())?;
    }
    tp.close_work(work);
    Ok(())
}

/// `__std_wait_for_threadpool_work_callbacks`: enter the same callback drain
/// used by the Win32 service.
pub(super) fn std_wait_for_threadpool_work_callbacks(
    state: &Arc<ServicesState>,
    work: u64,
    cancel: bool,
) -> Result<CallbackStart, ExitReason> {
    start_work_wait(
        state,
        &Win64Args {
            rcx: work,
            rdx: u64::from(cancel),
            r8: 0,
            r9: 0,
            rsp: 0,
        },
    )
}

pub(super) fn register(registry: &mut ImportRegistry, state: &Arc<ServicesState>) {
    {
        let mut tp = state.threadpool().lock().expect("threadpool state");
        tp.module_catalog = registry.module_catalog.clone();
        tp.trampolines = registry.dynamic_trampolines();
    }
    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CreateThreadpoolWork",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let callback = args.rcx;
            let context = args.rdx;
            if callback == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let environment = match read_environment(memory, args.r8)? {
                Ok(environment) => environment,
                Err(code) => return s.fail(cpu.gs_base, code, 0),
            };
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !validate_environment(&tp, &environment) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let Some(id) = tp.create_work(callback, context, environment) else {
                return s.fail(cpu.gs_base, ERROR_NOT_ENOUGH_MEMORY, 0);
            };
            Ok(id)
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "SubmitThreadpoolWork",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let work = args.rcx;
            if work == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.submit_work(work, 1) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    let s = Arc::clone(state);
    registry.register_callback_task(
        KERNEL32,
        "WaitForThreadpoolWorkCallbacks",
        ServiceStatus::Partial,
        move |args, _teb, _cpu, _memory| start_work_wait(&s, args),
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CloseThreadpoolWork",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let work = args.rcx;
            if work == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.works.contains_key(&work) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            tp.close_work(work);
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    // Timers
    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CreateThreadpoolTimer",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let callback = args.rcx;
            let context = args.rdx;
            if callback == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let environment = match read_environment(memory, args.r8)? {
                Ok(environment) => environment,
                Err(code) => return s.fail(cpu.gs_base, code, 0),
            };
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !validate_environment(&tp, &environment) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let Some(id) = tp.create_timer(callback, context, environment) else {
                return s.fail(cpu.gs_base, ERROR_NOT_ENOUGH_MEMORY, 0);
            };
            Ok(id)
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "SetThreadpoolTimer",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let timer = args.rcx;
            let pft = args.rdx;
            let period_ms = args.r8 as u32;
            let _window_ms = args.r9 as u32;
            if timer == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let due = read_filetime_due(&s, memory, pft)?;
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.timers.contains_key(&timer) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            tp.set_timer(timer, due, period_ms);
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    let s = Arc::clone(state);
    registry.register_callback_task(
        KERNEL32,
        "WaitForThreadpoolTimerCallbacks",
        ServiceStatus::Partial,
        move |args, teb, _cpu, _memory| start_timer_wait(&s, args, teb),
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CloseThreadpoolTimer",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let timer = args.rcx;
            if timer == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.timers.contains_key(&timer) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            tp.close_timer(timer);
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    // Waits
    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CreateThreadpoolWait",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let callback = args.rcx;
            let context = args.rdx;
            if callback == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let environment = match read_environment(memory, args.r8)? {
                Ok(environment) => environment,
                Err(code) => return s.fail(cpu.gs_base, code, 0),
            };
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !validate_environment(&tp, &environment) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let Some(id) = tp.create_wait(callback, context, environment) else {
                return s.fail(cpu.gs_base, ERROR_NOT_ENOUGH_MEMORY, 0);
            };
            Ok(id)
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "SetThreadpoolWait",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let wait = args.rcx;
            let handle = args.rdx;
            let pft = args.r8;
            if wait == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let timeout_ms = if pft == 0 {
                None
            } else {
                let raw = memory.read_u64(pft).map_err(ExitReason::MemoryFault)? as i64;
                if raw == 0 {
                    Some(0)
                } else if raw < 0 {
                    Some(((-raw) as u64 / TICKS_PER_MILLI) as u32)
                } else {
                    let now_ft = s.clock.now_filetime() as i64;
                    let delta = (raw - now_ft).max(0) as u64;
                    Some((delta / TICKS_PER_MILLI) as u32)
                }
            };
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.waits.contains_key(&wait) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            tp.set_wait(wait, handle, timeout_ms, s.clock.performance_count());
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    let s = Arc::clone(state);
    registry.register_callback_task(
        KERNEL32,
        "WaitForThreadpoolWaitCallbacks",
        ServiceStatus::Partial,
        move |args, teb, _cpu, _memory| start_wait_wait(&s, args, teb),
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CloseThreadpoolWait",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let wait = args.rcx;
            if wait == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.waits.contains_key(&wait) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            tp.close_wait(wait);
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    // Pools. The pool object's min/max metadata is validated and retained;
    // Xenora's cooperative scheduler does not create host worker threads.
    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CreateThreadpool",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            if args.rcx != 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let mut tp = s.threadpool().lock().expect("threadpool state");
            let Some(id) = tp.create_pool() else {
                return s.fail(cpu.gs_base, ERROR_NOT_ENOUGH_MEMORY, 0);
            };
            Ok(id)
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CloseThreadpool",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if let Some(pool) = tp.pools.get_mut(&args.rcx) {
                pool.closed = true;
            }
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "SetThreadpoolThreadMaximum",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let maximum = args.rdx as u32;
            let mut tp = s.threadpool().lock().expect("threadpool state");
            let valid = maximum != 0
                && tp.pools.get(&args.rcx).is_some_and(|pool| {
                    !pool.closed && (pool.minimum == 0 || maximum >= pool.minimum)
                });
            if valid && let Some(pool) = tp.pools.get_mut(&args.rcx) {
                pool.maximum = maximum;
            } else {
                let _ = s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "SetThreadpoolThreadMinimum",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let minimum = args.rdx as u32;
            let mut tp = s.threadpool().lock().expect("threadpool state");
            let valid = minimum != 0
                && tp
                    .pools
                    .get(&args.rcx)
                    .is_some_and(|pool| !pool.closed && minimum <= pool.maximum);
            if valid && let Some(pool) = tp.pools.get_mut(&args.rcx) {
                pool.minimum = minimum;
                return Ok(1);
            }
            s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0)
        },
    );

    // Cleanup groups.
    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CreateThreadpoolCleanupGroup",
        ServiceStatus::Partial,
        move |_args, cpu, _memory| {
            let mut tp = s.threadpool().lock().expect("threadpool state");
            let Some(id) = tp.create_cleanup_group() else {
                return s.fail(cpu.gs_base, ERROR_NOT_ENOUGH_MEMORY, 0);
            };
            Ok(id)
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CloseThreadpoolCleanupGroup",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if let Some(group) = tp.cleanup_groups.get_mut(&args.rcx) {
                group.closed = true;
            }
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    let s = Arc::clone(state);
    registry.register_callback_task(
        KERNEL32,
        "CloseThreadpoolCleanupGroupMembers",
        ServiceStatus::Partial,
        move |args, teb, _memory, _scratch| start_close_cleanup_group_members(&s, args, teb),
    );

    // One-shot simple callbacks.
    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "TrySubmitThreadpoolCallback",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            if args.rcx == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let environment = match read_environment(memory, args.r8)? {
                Ok(environment) => environment,
                Err(code) => return s.fail(cpu.gs_base, code, 0),
            };
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !validate_environment(&tp, &environment) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            if !tp.queue_simple(args.rcx, args.rdx, environment) {
                return s.fail(cpu.gs_base, ERROR_NOT_ENOUGH_MEMORY, 0);
            }
            Ok(1)
        },
    );

    // Instance finalizer registration. A valid instance exists only while its
    // callback invocation is active; after return the opaque value is dead.
    for (symbol, kind) in [
        ("SetEventWhenCallbackReturns", 0u8),
        ("ReleaseMutexWhenCallbackReturns", 1),
        ("ReleaseSemaphoreWhenCallbackReturns", 2),
        ("LeaveCriticalSectionWhenCallbackReturns", 3),
        ("FreeLibraryWhenCallbackReturns", 4),
    ] {
        let s = Arc::clone(state);
        registry.register_with_status(
            KERNEL32,
            symbol,
            ServiceStatus::Partial,
            move |args, cpu, _memory| {
                let mut tp = s.threadpool().lock().expect("threadpool state");
                let valid_argument = match kind {
                    0 | 1 | 3 | 4 => args.rdx != 0,
                    2 => args.rdx != 0 && args.r8 != 0 && args.r8 <= i32::MAX as u64,
                    _ => false,
                };
                let Some(instance) = tp.instances.get_mut(&args.rcx) else {
                    let _ = s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
                    return Ok(cpu.get(crate::cpu::Register::Rax));
                };
                if !instance.active
                    || !valid_argument
                    || instance.finalizers.len() >= MAX_FINALIZERS
                {
                    let _ = s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
                    return Ok(cpu.get(crate::cpu::Register::Rax));
                }
                let finalizer = match kind {
                    0 => Finalizer::Event(args.rdx),
                    1 => Finalizer::Mutex(args.rdx),
                    2 => Finalizer::Semaphore(args.rdx, args.r8 as u32),
                    3 => Finalizer::CriticalSection(args.rdx),
                    _ => Finalizer::Library(args.rdx),
                };
                instance.finalizers.push(finalizer);
                Ok(cpu.get(crate::cpu::Register::Rax))
            },
        );
    }

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "CallbackMayRunLong",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let mut tp = s.threadpool().lock().expect("threadpool state");
            let Some(instance) = tp.instances.get_mut(&args.rcx) else {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            };
            if !instance.active {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            instance.may_run_long = true;
            Ok(1)
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "DisassociateCurrentThreadFromCallback",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if let Some(instance) = tp.instances.get_mut(&args.rcx)
                && instance.active
            {
                instance.disassociated = true;
            } else {
                let _ = s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            Ok(cpu.get(crate::cpu::Register::Rax))
        },
    );

    // Ex forms and timer state query.
    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "IsThreadpoolTimerSet",
        ServiceStatus::Partial,
        move |args, cpu, _memory| {
            let tp = s.threadpool().lock().expect("threadpool state");
            if args.rcx == 0 || !tp.timers.contains_key(&args.rcx) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            Ok(u64::from(
                tp.timers
                    .get(&args.rcx)
                    .is_some_and(|timer| timer.due.is_some()),
            ))
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "SetThreadpoolTimerEx",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let timer = args.rcx;
            if timer == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let due = read_filetime_due(&s, memory, args.rdx)?;
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.timers.contains_key(&timer) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            tp.set_timer(timer, due, args.r8 as u32);
            Ok(1)
        },
    );

    let s = Arc::clone(state);
    registry.register_with_status(
        KERNEL32,
        "SetThreadpoolWaitEx",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let wait = args.rcx;
            if wait == 0 {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            let timeout_ms = if args.r8 == 0 {
                None
            } else {
                let raw = memory.read_u64(args.r8).map_err(ExitReason::MemoryFault)? as i64;
                if raw == 0 {
                    Some(0)
                } else if raw < 0 {
                    Some(((-raw) as u64 / TICKS_PER_MILLI) as u32)
                } else {
                    let now_ft = s.clock.now_filetime() as i64;
                    Some((((raw - now_ft).max(0) as u64) / TICKS_PER_MILLI) as u32)
                }
            };
            let mut tp = s.threadpool().lock().expect("threadpool state");
            if !tp.waits.contains_key(&wait) {
                return s.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
            }
            tp.set_wait(wait, args.rdx, timeout_ms, s.clock.performance_count());
            Ok(1)
        },
    );

    for symbol in [
        "CreateThreadpoolWork",
        "SubmitThreadpoolWork",
        "WaitForThreadpoolWorkCallbacks",
        "CloseThreadpoolWork",
        "CreateThreadpoolTimer",
        "SetThreadpoolTimer",
        "WaitForThreadpoolTimerCallbacks",
        "CloseThreadpoolTimer",
        "CreateThreadpoolWait",
        "SetThreadpoolWait",
        "WaitForThreadpoolWaitCallbacks",
        "CloseThreadpoolWait",
        "CreateThreadpool",
        "CloseThreadpool",
        "SetThreadpoolThreadMaximum",
        "SetThreadpoolThreadMinimum",
        "CreateThreadpoolCleanupGroup",
        "CloseThreadpoolCleanupGroup",
        "CloseThreadpoolCleanupGroupMembers",
        "TrySubmitThreadpoolCallback",
        "SetEventWhenCallbackReturns",
        "ReleaseMutexWhenCallbackReturns",
        "ReleaseSemaphoreWhenCallbackReturns",
        "LeaveCriticalSectionWhenCallbackReturns",
        "FreeLibraryWhenCallbackReturns",
        "CallbackMayRunLong",
        "DisassociateCurrentThreadFromCallback",
        "IsThreadpoolTimerSet",
        "SetThreadpoolTimerEx",
        "SetThreadpoolWaitEx",
    ] {
        for api in [THREADPOOL_API, THREADPOOL_API_2, THREADPOOL_API_DOWNLEVEL] {
            registry.alias(api, KERNEL32, symbol);
        }
        registry.set_status(KERNEL32, symbol, ServiceStatus::Partial);
    }
}

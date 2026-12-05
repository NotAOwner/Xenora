// SPDX-License-Identifier: GPL-3.0-or-later

//! Deterministic `SetTimer`/`KillTimer` timers on the injected guest clock.
//!
//! A timer never runs on a host thread. When its expiry passes, the next
//! `PeekMessage` or `GetMessage` of the owning thread materializes one
//! `WM_TIMER` record, exactly as Windows coalesces timer messages. `lParam`
//! carries the `TIMERPROC`, which `DispatchMessageA/W` invokes.

use super::windows::WindowState;
use super::{
    ERROR_INVALID_PARAMETER, ERROR_INVALID_WINDOW_HANDLE, MessageState, PostedMessage,
    ServicesState, WM_TIMER,
};
use crate::imports::{ImportRegistry, ServiceStatus};
use crate::services::events::TICKS_PER_MILLI;
use std::sync::{Arc, Mutex};

/// `(owning thread, window or zero, timer id)`.
pub(super) type TimerKey = (u32, u64, u64);

pub(super) struct Timer {
    period: u32,
    next_due: u64,
    procedure: u64,
}

/// winuser.h `USER_TIMER_MINIMUM` and `USER_TIMER_MAXIMUM`.
const MINIMUM_PERIOD: u32 = 10;
const MAXIMUM_PERIOD: u32 = 0x7fff_ffff;
const MAX_TIMERS: usize = 256;

/// Produce the due `WM_TIMER` records of one thread. A timer that already has
/// an undelivered record does not queue a second one.
pub(super) fn materialize(state: &ServicesState, messages: &mut MessageState, thread: u32) {
    let now = state.clock.performance_count();
    let mut due = Vec::new();
    for (&key, timer) in messages.timers.iter() {
        if key.0 == thread && timer.next_due <= now {
            due.push((key, timer.period, timer.procedure));
        }
    }
    for (key, period, procedure) in due {
        let (_, hwnd, id) = key;
        let queue = messages.queues.entry(thread).or_default();
        let queued = queue.iter().any(|message| {
            message.message == WM_TIMER && message.hwnd == hwnd && message.wparam == id
        });
        if queued || queue.len() >= super::MAX_POSTED_MESSAGES {
            continue;
        }
        queue.push_back(PostedMessage {
            hwnd,
            message: WM_TIMER,
            wparam: id,
            lparam: procedure,
            time: state.uptime_millis() as u32,
        });
        if let Some(timer) = messages.timers.get_mut(&key) {
            timer.next_due = now.saturating_add(u64::from(period) * TICKS_PER_MILLI);
        }
    }
}

/// The next expiry of the thread's timers, used to wake a blocked GetMessage.
pub(super) fn next_deadline(messages: &MessageState, thread: u32) -> Option<u64> {
    messages
        .timers
        .iter()
        .filter(|(key, _)| key.0 == thread)
        .map(|(_, timer)| timer.next_due)
        .min()
}

/// Destroying a window destroys its timers, as on Windows.
pub(super) fn remove_window(messages: &mut MessageState, hwnd: u64) {
    messages.timers.retain(|key, _| key.1 != hwnd);
}

pub(super) fn register(
    registry: &mut ImportRegistry,
    state: &Arc<ServicesState>,
    windows: &Arc<Mutex<WindowState>>,
    messages: &Arc<Mutex<MessageState>>,
) {
    let set_windows = Arc::clone(windows);
    let set_messages = Arc::clone(messages);
    let set_state = Arc::clone(state);
    registry.register_with_status(
        super::MODULE,
        "SetTimer",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let teb = cpu.gs_base;
            let thread = set_state.thread_id_of(teb);
            let hwnd = args.rcx;
            let procedure = args.r9;
            if hwnd != 0 {
                let windows = set_windows.lock().expect("guest window state");
                match windows.owner_of(hwnd) {
                    Some(owner) if owner == thread => {}
                    _ => return set_state.fail(teb, ERROR_INVALID_WINDOW_HANDLE, 0),
                }
            }
            if procedure != 0 && memory.fetch_instruction_byte(procedure).is_err() {
                return set_state.fail(teb, ERROR_INVALID_PARAMETER, 0);
            }
            let period = (args.r8 as u32).clamp(MINIMUM_PERIOD, MAXIMUM_PERIOD);
            let deadline = set_state
                .deadline(period)
                .expect("a clamped timer period is finite");
            let mut messages = set_messages.lock().expect("guest message queues");
            super::prune_message_queues(&set_state, &mut messages);
            let id = if hwnd == 0 {
                // A thread timer gets a fresh identifier; the caller's
                // nIDEvent is ignored, as documented.
                let mut id = messages.next_timer_id.max(1);
                while messages.timers.contains_key(&(thread, 0, id)) {
                    id = id.wrapping_add(1).max(1);
                }
                messages.next_timer_id = id.wrapping_add(1).max(1);
                id
            } else {
                args.rdx
            };
            let key = (thread, hwnd, id);
            if !messages.timers.contains_key(&key) && messages.timers.len() >= MAX_TIMERS {
                return set_state.fail(teb, super::ERROR_NOT_ENOUGH_QUOTA, 0);
            }
            messages.timers.insert(
                key,
                Timer {
                    period,
                    next_due: deadline,
                    procedure,
                },
            );
            Ok(id)
        },
    );

    let kill_windows = Arc::clone(windows);
    let kill_messages = Arc::clone(messages);
    let kill_state = Arc::clone(state);
    registry.register_with_status(
        super::MODULE,
        "KillTimer",
        ServiceStatus::Partial,
        move |args, cpu, _| {
            let teb = cpu.gs_base;
            let thread = kill_state.thread_id_of(teb);
            let hwnd = args.rcx;
            if hwnd != 0 {
                let windows = kill_windows.lock().expect("guest window state");
                match windows.owner_of(hwnd) {
                    Some(owner) if owner == thread => {}
                    _ => return kill_state.fail(teb, ERROR_INVALID_WINDOW_HANDLE, 0),
                }
            }
            let mut messages = kill_messages.lock().expect("guest message queues");
            if messages.timers.remove(&(thread, hwnd, args.rdx)).is_some() {
                Ok(1)
            } else {
                kill_state.fail(teb, ERROR_INVALID_PARAMETER, 0)
            }
        },
    );
}

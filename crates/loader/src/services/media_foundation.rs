// SPDX-License-Identifier: GPL-3.0-or-later
//! Media Foundation platform reference accounting and clock. FULL and
//! NOSOCKET startup are admitted with reference counting; media objects and
//! the source reader live in the mfreadwrite module. No MF networking, work
//! queues or protected-content pipeline is implemented.
use super::ServicesState;
use crate::cpu::ExitReason;
use crate::imports::{ImportRegistry, ServiceStatus};
use std::sync::{Arc, Mutex};

const MODULE: &str = "mfplat.dll";
const MF_VERSION: u32 = 0x0002_0070;
const BAD_VERSION: u64 = 0xC00D_36E3;
const INVALID_ARG: u64 = 0x8007_0057;
const LIMIT: ExitReason = ExitReason::IllegalInstruction(0xFE);

pub(super) fn register(registry: &mut ImportRegistry, state: &Arc<ServicesState>) {
    let count = Arc::new(Mutex::new(0u32));
    let start_count = Arc::clone(&count);
    registry.register_with_status(
        MODULE,
        "MFStartup",
        ServiceStatus::Partial,
        move |args, _, _| {
            if args.rcx as u32 != MF_VERSION {
                return Ok(BAD_VERSION);
            }
            if args.rdx as u32 > 1 {
                return Ok(INVALID_ARG);
            }
            // FULL and NOSOCKET are both admitted with process reference
            // counting; MF networking remains unimplemented in either mode.
            let mut depth = start_count.lock().expect("MF startup count");
            *depth = depth.checked_add(1).ok_or(LIMIT)?;
            Ok(0)
        },
    );
    registry.register_with_status(
        MODULE,
        "MFShutdown",
        ServiceStatus::Partial,
        move |_, _, _| {
            let mut depth = count.lock().expect("MF startup count");
            *depth = depth.checked_sub(1).ok_or(LIMIT)?;
            Ok(0)
        },
    );
    let clock = Arc::clone(&state.clock);
    registry.register_with_status(
        MODULE,
        "MFGetSystemTime",
        ServiceStatus::Partial,
        move |_, _, _| Ok(clock.performance_count().min(i64::MAX as u64)),
    );
}

// SPDX-License-Identifier: GPL-3.0-or-later

//! UCRT wide tokenization: the `wcstok` and `wcstok_s` exports.
//!
//! Microsoft documents the modern three-argument ABI for both names
//! (`wchar_t *wcstok(wchar_t *, const wchar_t *, wchar_t **)` and the secure
//! `wcstok_s` with the same parameter list). Tokenization is destructive: each
//! call replaces the one delimiter that ends the returned token with a null
//! wide character, and nothing else in the input changes. The caller's context
//! pointer carries the scan position between calls, so two strings can be
//! tokenized at once and the delimiter set may differ on every call.
//!
//! `_wcstok` is not an export. The UCRT `<corecrt_wstring.h>` defines it as a
//! `static __inline` that calls `wcstok(string, delimiter, 0)`, so a guest
//! built against UCRT never imports it. Xenora binds the two exported names
//! and models that inline's null-context call through a CRT-instance position,
//! the same shape the narrow `strtok` keeps.
//!
//! The secure form validates its parameters before touching guest memory:
//! a null context, a null delimiter set, or a null string whose context is
//! already null dispatches the process invalid-parameter handler, then sets
//! `EINVAL` and answers null if the handler returns. An inaccessible
//! delimiter set, string or context is a memory fault, not a validation
//! failure, and it happens before any byte of the string is rewritten.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::cpu::ExitReason;
use crate::imports::{CallbackStart, ImportRegistry, ServiceStatus};
use crate::memory::{GuestMemory, MemoryError};

use super::ServicesState;
use super::crt_callbacks::start_invalid_parameter_null;

const UCRT: &str = "ucrtbase.dll";
const UCRT_STRING_API: &str = "api-ms-win-crt-string-l1-1-0.dll";

fn fault(error: MemoryError) -> ExitReason {
    ExitReason::MemoryFault(error)
}

fn read_unit(memory: &GuestMemory, address: u64) -> Result<u16, ExitReason> {
    memory.read_u16(address).map_err(fault)
}

/// The delimiter set of one call. The public contract lets the set change
/// between calls, so it is read again every time and never cached.
fn delimiter_set(memory: &GuestMemory, delimiters: u64) -> Result<BTreeSet<u16>, ExitReason> {
    let mut set = BTreeSet::new();
    let mut address = delimiters;
    loop {
        let unit = read_unit(memory, address)?;
        if unit == 0 {
            return Ok(set);
        }
        set.insert(unit);
        address = address.checked_add(2).ok_or(fault(MemoryError::Overflow))?;
    }
}

/// One tokenization step from `current`.
///
/// Returns the token address, if any, and the position the next call resumes
/// from. The resume position is past the replaced delimiter, or zero when the
/// input is exhausted — including a token that runs to the final terminator.
/// Zero therefore makes every later call answer null.
///
/// `context_slot` is the caller-owned context when the call has one. It is
/// validated together with the delimiter slot before the string is rewritten,
/// so an inaccessible context cannot leave a truncated token behind.
fn next_token(
    memory: &mut GuestMemory,
    mut current: u64,
    delimiters: u64,
    context_slot: Option<u64>,
) -> Result<(Option<u64>, u64), ExitReason> {
    if current == 0 {
        return Ok((None, 0));
    }
    let set = delimiter_set(memory, delimiters)?;
    loop {
        let unit = read_unit(memory, current)?;
        if unit == 0 {
            // Only delimiters remain: the input is exhausted.
            return Ok((None, 0));
        }
        if !set.contains(&unit) {
            break;
        }
        current = current.checked_add(2).ok_or(fault(MemoryError::Overflow))?;
    }
    let token = current;
    loop {
        let unit = read_unit(memory, current)?;
        if unit == 0 {
            // The token ends at the string terminator, which stays in place.
            return Ok((Some(token), 0));
        }
        if set.contains(&unit) {
            if let Some(slot) = context_slot {
                memory.check_write(slot, 8).map_err(fault)?;
            }
            memory.check_write(current, 2).map_err(fault)?;
            memory.write_u16(current, 0).map_err(fault)?;
            let resume = current.checked_add(2).ok_or(fault(MemoryError::Overflow))?;
            return Ok((Some(token), resume));
        }
        current = current.checked_add(2).ok_or(fault(MemoryError::Overflow))?;
    }
}

/// `wcstok_s`: the secure tokenizer. Its documented error table is applied
/// before the string is read, and a continuing invalid-parameter handler is
/// followed by `EINVAL` and a null answer.
pub(super) fn wcstok_s(
    state: &Arc<ServicesState>,
    memory: &mut GuestMemory,
    string: u64,
    delimiters: u64,
    context: u64,
    scratch: u64,
) -> Result<CallbackStart, ExitReason> {
    if context == 0 || delimiters == 0 {
        return start_invalid_parameter_null(state, memory, scratch);
    }
    let current = if string != 0 {
        string
    } else {
        memory.read_u64(context).map_err(fault)?
    };
    // The documented table's first row: a null string whose context holds a
    // null pointer is a validation failure, not the end of a token stream.
    if string == 0 && current == 0 {
        return start_invalid_parameter_null(state, memory, scratch);
    }
    let (token, resume) = next_token(memory, current, delimiters, Some(context))?;
    memory.write_u64(context, resume).map_err(fault)?;
    Ok(CallbackStart::Return(token.unwrap_or(0)))
}

/// `wcstok`: the ISO three-argument form. It performs no documented parameter
/// validation. A null delimiter set or a null context cannot be dereferenced,
/// so both answer null rather than guessing; the null-context call is the path
/// the UCRT header's `_wcstok` inline takes, and it keeps the CRT-instance
/// position.
pub(super) fn wcstok(
    state: &ServicesState,
    memory: &mut GuestMemory,
    string: u64,
    delimiters: u64,
    context: u64,
) -> Result<u64, ExitReason> {
    if delimiters == 0 {
        return Ok(0);
    }
    if context == 0 {
        // One guard covers the read and the write, so a concurrent call cannot
        // observe a position from halfway through this step.
        let mut position = state
            .crt_wcstok_position
            .lock()
            .expect("wcstok scan position");
        let current = if string != 0 { string } else { *position };
        let (token, resume) = next_token(memory, current, delimiters, None)?;
        *position = resume;
        return Ok(token.unwrap_or(0));
    }
    let current = if string != 0 {
        string
    } else {
        memory.read_u64(context).map_err(fault)?
    };
    let (token, resume) = next_token(memory, current, delimiters, Some(context))?;
    memory.write_u64(context, resume).map_err(fault)?;
    Ok(token.unwrap_or(0))
}

/// Register both exports. They stay out of the typed catalog because the
/// secure form dispatches the process invalid-parameter handler, which the
/// typed adapters cannot express.
pub(super) fn register(registry: &mut ImportRegistry, state: &Arc<ServicesState>) {
    let secure_state = Arc::clone(state);
    registry.register_callback_task(
        UCRT,
        "wcstok_s",
        ServiceStatus::Implemented,
        move |args, _teb, memory, scratch| {
            wcstok_s(&secure_state, memory, args.rcx, args.rdx, args.r8, scratch)
        },
    );
    registry.alias(UCRT_STRING_API, UCRT, "wcstok_s");

    let plain_state = Arc::clone(state);
    registry.register_callback_task(
        UCRT,
        "wcstok",
        ServiceStatus::Partial,
        move |args, _teb, memory, _scratch| {
            wcstok(&plain_state, memory, args.rcx, args.rdx, args.r8).map(CallbackStart::Return)
        },
    );
    registry.alias(UCRT_STRING_API, UCRT, "wcstok");
}

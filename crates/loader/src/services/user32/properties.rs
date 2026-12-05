// SPDX-License-Identifier: GPL-3.0-or-later

//! Per-window private data: `GWLP_USERDATA`, `GWLP_WNDPROC`, the styles and
//! the bounded `cbWndExtra` byte buffer of the class.
//!
//! Offsets and indices follow the public Microsoft Learn documentation. On
//! x64 the pointer-sized forms require an eight-byte-aligned extra offset and
//! eight bytes in range; the 32-bit forms require four. The narrow forms do
//! not truncate pointers: pointer-valued indices are refused instead.

use super::windows::WindowState;
use super::{ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, ServicesState};
use crate::imports::{ImportRegistry, ServiceStatus};
use crate::memory::GuestMemory;
use std::sync::{Arc, Mutex};

const MODULE: &str = super::MODULE;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;

pub(super) const MAX_WND_EXTRA: usize = 256;

const GWLP_WNDPROC: i32 = -4;
const GWLP_HINSTANCE: i32 = -6;
const GWLP_USERDATA: i32 = -21;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const WS_OVERLAPPEDWINDOW: u32 = 0x00cf_0000;

/// The width of one access: eight bytes for `*WindowLongPtr*`, four for the
/// 32-bit forms.
fn extra_range(index: i32, extra: usize, wide: bool) -> Result<usize, u32> {
    if index < 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let offset = index as usize;
    let (alignment, size) = if wide { (8, 8) } else { (4, 4) };
    if !offset.is_multiple_of(alignment) || offset.checked_add(size).is_none_or(|end| end > extra) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(offset)
}

fn get(windows: &WindowState, hwnd: u64, index: i32, wide: bool) -> Result<u64, u32> {
    let window = windows.get(hwnd).ok_or(ERROR_INVALID_WINDOW_HANDLE)?;
    if index >= 0 {
        let offset = extra_range(index, window.extra.len(), wide)?;
        let bytes = &window.extra[offset..];
        return Ok(if wide {
            u64::from_le_bytes(bytes[..8].try_into().unwrap())
        } else {
            u64::from(u32::from_le_bytes(bytes[..4].try_into().unwrap()))
        });
    }
    match index {
        GWL_STYLE => Ok(u64::from(window.style)),
        GWL_EXSTYLE => Ok(u64::from(window.ex_style)),
        GWLP_USERDATA if wide => Ok(window.userdata),
        GWLP_WNDPROC if wide => Ok(window.wndproc),
        GWLP_HINSTANCE if wide => windows.instance_of(hwnd).ok_or(ERROR_INVALID_WINDOW_HANDLE),
        // The 32-bit forms cannot return a pointer without truncating it.
        GWLP_USERDATA | GWLP_WNDPROC | GWLP_HINSTANCE => Err(ERROR_NOT_SUPPORTED),
        _ => Err(ERROR_INVALID_PARAMETER),
    }
}

fn set(
    windows: &mut WindowState,
    memory: &GuestMemory,
    hwnd: u64,
    owner: u32,
    index: i32,
    value: u64,
    wide: bool,
) -> Result<u64, u32> {
    let window = windows.owned_window(hwnd, owner)?;
    if index >= 0 {
        let offset = extra_range(index, window.extra.len(), wide)?;
        let previous = if wide {
            u64::from_le_bytes(window.extra[offset..offset + 8].try_into().unwrap())
        } else {
            u64::from(u32::from_le_bytes(
                window.extra[offset..offset + 4].try_into().unwrap(),
            ))
        };
        if wide {
            window.extra[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        } else {
            window.extra[offset..offset + 4].copy_from_slice(&(value as u32).to_le_bytes());
        }
        return Ok(previous);
    }
    match index {
        GWL_STYLE => {
            let style = value as u32;
            if style & !WS_OVERLAPPEDWINDOW != 0 {
                return Err(ERROR_NOT_SUPPORTED);
            }
            Ok(u64::from(std::mem::replace(&mut window.style, style)))
        }
        GWL_EXSTYLE => {
            if value as u32 != 0 {
                return Err(ERROR_NOT_SUPPORTED);
            }
            Ok(u64::from(std::mem::replace(&mut window.ex_style, 0)))
        }
        GWLP_USERDATA if wide => Ok(std::mem::replace(&mut window.userdata, value)),
        GWLP_WNDPROC if wide => {
            if value == 0 || memory.fetch_instruction_byte(value).is_err() {
                return Err(ERROR_INVALID_PARAMETER);
            }
            Ok(std::mem::replace(&mut window.wndproc, value))
        }
        GWLP_USERDATA | GWLP_WNDPROC | GWLP_HINSTANCE => Err(ERROR_NOT_SUPPORTED),
        _ => Err(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn register(
    registry: &mut ImportRegistry,
    state: &Arc<ServicesState>,
    windows: &Arc<Mutex<WindowState>>,
) {
    for (symbol, wide, setting) in [
        ("GetWindowLongPtrA", true, false),
        ("GetWindowLongPtrW", true, false),
        ("GetWindowLongA", false, false),
        ("GetWindowLongW", false, false),
        ("SetWindowLongPtrA", true, true),
        ("SetWindowLongPtrW", true, true),
        ("SetWindowLongA", false, true),
        ("SetWindowLongW", false, true),
    ] {
        let windows = Arc::clone(windows);
        let state = Arc::clone(state);
        registry.register_with_status(
            MODULE,
            symbol,
            ServiceStatus::Partial,
            move |args, cpu, memory| {
                let teb = cpu.gs_base;
                let index = args.rdx as u32 as i32;
                let mut windows = windows.lock().expect("guest windows");
                let result = if setting {
                    let owner = state.thread_id_of(teb);
                    set(&mut windows, memory, args.rcx, owner, index, args.r8, wide)
                } else {
                    get(&windows, args.rcx, index, wide)
                };
                match result {
                    Ok(previous) => Ok(previous),
                    Err(error) => state.fail(teb, error, 0),
                }
            },
        );
    }
}

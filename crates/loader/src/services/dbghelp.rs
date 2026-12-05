// SPDX-License-Identifier: GPL-3.0-or-later

//! Guest-only DbgHelp services. Layouts follow Microsoft's public dbghelp.h
//! documentation (SYMBOL_INFO, SYMBOL_INFOW, IMAGEHLP_MODULE64 and
//! IMAGEHLP_MODULEW64). The module catalog is the only source of symbols.
use super::modules::ModuleCatalog;
use super::{
    CURRENT_PROCESS, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_ADDRESS, ERROR_INVALID_HANDLE,
    ERROR_INVALID_PARAMETER, ERROR_NOACCESS, ERROR_NOT_ENOUGH_MEMORY, GuestObject, ObjectState,
    ServicesState,
};
use crate::cpu::ExitReason;
use crate::export_table::{ExportTable, ExportTarget};
use crate::imports::{CallbackStart, CallbackStep, CallbackTask, ImportRegistry, ServiceStatus};
use crate::memory::{DebugImage, GuestMemory};
use std::collections::BTreeMap;
use std::sync::Arc;
use xenora_import_gen::demangle::demangle_with_flags;

#[path = "dbghelp/minidump.rs"]
mod minidump;
#[path = "dbghelp/stackwalk.rs"]
mod stackwalk;

const DLL: &str = "dbghelp.dll";
const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_PROC_NOT_FOUND: u32 = 127;
const MAX_STRING: u64 = 4096;
const SYMOPT_CASE_INSENSITIVE: u32 = 1;
const SYMOPT_UNDNAME: u32 = 2;
const SYMOPT_EXACT_SYMBOLS: u32 = 0x400;
const SYMBOL_INFO_SIZE: u32 = 88;
const SYMBOL_NAME_OFFSET: usize = 84;
const SYM_FLAG_EXPORT: u32 = 0x200;

#[derive(Default)]
pub(super) struct DebugHelpState {
    sessions: BTreeMap<u64, bool>,
    options: u32,
}

fn local_process(objects: &ObjectState, handle: u64) -> bool {
    handle == CURRENT_PROCESS || matches!(objects.handles.get(&handle), Some(GuestObject::Process))
}

pub(super) fn valid_process(state: &ServicesState, handle: u64) -> bool {
    local_process(&state.objects.lock().expect("guest objects"), handle)
}

pub(super) fn initialized(state: &ServicesState, handle: u64) -> bool {
    valid_process(state, handle)
        && state
            .dbghelp
            .lock()
            .expect("debug help state")
            .sessions
            .contains_key(&handle)
}

fn invaded(state: &ServicesState, handle: u64) -> Result<bool, u32> {
    if !valid_process(state, handle) {
        return Err(ERROR_INVALID_HANDLE);
    }
    state
        .dbghelp
        .lock()
        .expect("debug help state")
        .sessions
        .get(&handle)
        .copied()
        .ok_or(ERROR_INVALID_PARAMETER)
}

pub(super) struct DebugModule {
    pub(super) base: u64,
    pub(super) size: u32,
    pub(super) checksum: u32,
    pub(super) timestamp: u32,
    pub(super) name: String,
    pub(super) image_name: String,
    exports: Option<Arc<ExportTable>>,
}

impl DebugModule {
    fn contains(&self, address: u64) -> bool {
        address
            .checked_sub(self.base)
            .is_some_and(|offset| offset < u64::from(self.size))
    }
}

fn image_metadata(memory: &GuestMemory, base: u64, size: u32) -> Result<(u32, u32), u32> {
    let invalid = ERROR_INVALID_ADDRESS;
    let read16 = |address| memory.read_u16(address).map_err(|_| invalid);
    let read32 = |address| memory.read_u32(address).map_err(|_| invalid);
    if size < 64 || read16(base)? != 0x5a4d {
        return Err(invalid);
    }
    let pe = read32(base + 0x3c)?;
    if pe.checked_add(92).is_none_or(|end| end > size) {
        return Err(invalid);
    }
    let header = base.checked_add(u64::from(pe)).ok_or(invalid)?;
    if read32(header)? != 0x4550 || read16(header + 4)? != 0x8664 || read16(header + 24)? != 0x20b {
        return Err(invalid);
    }
    Ok((read32(header + 24 + 64)?, read32(header + 8)?))
}

pub(super) fn debug_modules(
    catalog: &ModuleCatalog,
    state: &ServicesState,
    memory: &GuestMemory,
) -> Result<Vec<DebugModule>, u32> {
    let mut images = memory.package_debug_images.clone();
    if let Some(modules) = catalog.get() {
        images.extend(modules.debug_images());
    }
    if let Some(image) = memory.main_image
        && !images.iter().any(|module| module.base == image.base)
    {
        let mut path = state.spawn_image_name();
        if path.is_empty() {
            path = state
                .crt_arguments()
                .for_command_line()
                .first()
                .cloned()
                .unwrap_or_default();
        }
        images.insert(
            0,
            DebugImage {
                name: path,
                base: image.base,
                size: image.size,
                exports: None,
            },
        );
    }
    images
        .into_iter()
        .map(
            |DebugImage {
                 name: image_name,
                 base,
                 size,
                 exports,
             }| {
                let (checksum, timestamp) = image_metadata(memory, base, size)?;
                let filename = image_name.rsplit(['\\', '/']).next().unwrap_or(&image_name);
                let name = filename
                    .rsplit_once('.')
                    .map_or(filename, |(name, _)| name)
                    .to_owned();
                Ok(DebugModule {
                    base,
                    size,
                    checksum,
                    timestamp,
                    name,
                    image_name,
                    exports,
                })
            },
        )
        .collect()
}

fn session_modules(
    catalog: &ModuleCatalog,
    state: &ServicesState,
    memory: &GuestMemory,
    handle: u64,
) -> Result<Vec<DebugModule>, u32> {
    if invaded(state, handle)? {
        let mut modules = debug_modules(catalog, state, memory)?;
        // The exact-symbol option prohibits the export fallback. There are no
        // external symbol sources in this guest-only service.
        if state.dbghelp.lock().expect("debug help state").options & SYMOPT_EXACT_SYMBOLS != 0 {
            for module in &mut modules {
                module.exports = None;
            }
        }
        Ok(modules)
    } else {
        Ok(Vec::new())
    }
}

fn read_string(memory: &GuestMemory, address: u64, wide: bool) -> Result<String, u32> {
    if address == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut units = Vec::new();
    for i in 0..MAX_STRING {
        let slot = address
            .checked_add(i * if wide { 2 } else { 1 })
            .ok_or(ERROR_NOACCESS)?;
        let unit = if wide {
            memory.read_u16(slot)
        } else {
            memory.read_u8(slot).map(u16::from)
        }
        .map_err(|_| ERROR_NOACCESS)?;
        if unit == 0 {
            return if wide {
                String::from_utf16(&units).map_err(|_| ERROR_INVALID_PARAMETER)
            } else {
                String::from_utf8(units.into_iter().map(|unit| unit as u8).collect())
                    .map_err(|_| ERROR_INVALID_PARAMETER)
            };
        }
        units.push(unit);
    }
    Err(ERROR_INVALID_PARAMETER)
}

fn encoded(text: &str, wide: bool) -> (Vec<u8>, usize) {
    if wide {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let count = units.len() - 1;
        (
            units.into_iter().flat_map(u16::to_le_bytes).collect(),
            count,
        )
    } else {
        (text.bytes().chain([0]).collect(), text.len())
    }
}

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn write_module_info(
    memory: &mut GuestMemory,
    address: u64,
    module: &DebugModule,
    wide: bool,
) -> Result<u64, u32> {
    let width = if wide { 2 } else { 1 };
    let size = if wide { 3264 } else { 1680 };
    if memory.read_u32(address).map_err(|_| ERROR_NOACCESS)? != size as u32 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut bytes = vec![0; size];
    put32(&mut bytes, 0, size as u32);
    put64(&mut bytes, 8, module.base);
    put32(&mut bytes, 16, module.size);
    put32(&mut bytes, 20, module.timestamp);
    put32(&mut bytes, 24, module.checksum);
    if let Some(exports) = &module.exports {
        put32(
            &mut bytes,
            28,
            exports
                .entries
                .iter()
                .filter(|entry| matches!(entry.target, ExportTarget::ExportRva(_)))
                .count() as u32,
        );
        put32(&mut bytes, 32, 4); // SymExport
        put32(&mut bytes, if wide { 3236 } else { 1656 }, 1); // GlobalSymbols
        put32(&mut bytes, if wide { 3248 } else { 1668 }, 1); // Publics
    }
    let mut cursor = 36;
    for (text, capacity) in [
        (&module.name, 32),
        (&module.image_name, 256),
        (&module.image_name, 256),
    ] {
        let mut count = 0;
        let mut end = 0;
        for (index, character) in text.char_indices() {
            let units = if wide {
                character.len_utf16()
            } else {
                character.len_utf8()
            };
            if count + units >= capacity {
                break;
            }
            count += units;
            end = index + character.len_utf8();
        }
        let (name, _) = encoded(&text[..end], wide);
        let copy_bytes = count * width;
        bytes[cursor..cursor + copy_bytes].copy_from_slice(&name[..copy_bytes]);
        cursor += capacity * width;
    }
    put32(&mut bytes, if wide { 3252 } else { 1672 }, 0x8664);
    memory
        .write_bytes(address, &bytes)
        .map_err(|_| ERROR_NOACCESS)?;
    Ok(1)
}

fn write_symbol(
    memory: &mut GuestMemory,
    output: u64,
    module: &DebugModule,
    address: u64,
    name: &str,
    wide: bool,
) -> Result<(), u32> {
    if memory.read_u32(output).map_err(|_| ERROR_NOACCESS)? != SYMBOL_INFO_SIZE {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let capacity = memory
        .read_u32(output.checked_add(80).ok_or(ERROR_NOACCESS)?)
        .map_err(|_| ERROR_NOACCESS)?;
    let (name, count) = encoded(name, wide);
    if count >= capacity as usize {
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    let mut bytes = vec![0; (SYMBOL_NAME_OFFSET + name.len()).max(SYMBOL_INFO_SIZE as usize)];
    put32(&mut bytes, 0, SYMBOL_INFO_SIZE);
    put64(&mut bytes, 32, module.base);
    put32(&mut bytes, 40, SYM_FLAG_EXPORT);
    put64(&mut bytes, 56, address);
    put32(&mut bytes, 76, count as u32);
    put32(&mut bytes, 80, capacity);
    bytes[SYMBOL_NAME_OFFSET..SYMBOL_NAME_OFFSET + name.len()].copy_from_slice(&name);
    memory
        .write_bytes(output, &bytes)
        .map_err(|_| ERROR_NOACCESS)
}

fn symbols(module: &DebugModule) -> impl Iterator<Item = (u64, &str)> {
    module
        .exports
        .iter()
        .flat_map(|table| &table.entries)
        .filter_map(|entry| {
            let ExportTarget::ExportRva(rva) = entry.target else {
                return None;
            };
            (rva < module.size).then_some((module.base + u64::from(rva), &entry.names))
        })
        .flat_map(|(address, names)| names.iter().map(move |name| (address, name.as_str())))
}

fn symbol_name(state: &ServicesState, name: &str) -> String {
    if state.dbghelp.lock().expect("debug help state").options & SYMOPT_UNDNAME != 0 {
        demangle_with_flags(name, 0x1000).unwrap_or_else(|| name.to_owned())
    } else {
        name.to_owned()
    }
}

struct Enumeration {
    names: u64,
    offsets: Vec<(u64, u64)>,
    next: usize,
    callback: u64,
    context: u64,
}
impl Enumeration {
    fn step(&mut self, memory: &mut GuestMemory, proceed: bool) -> CallbackStep {
        if proceed && let Some(&(name, base)) = self.offsets.get(self.next) {
            self.next += 1;
            return CallbackStep::Call {
                entry: self.callback,
                args: [name, base, self.context, 0],
            };
        }
        memory.release_module_data(self.names);
        CallbackStep::Return(1)
    }
}
impl CallbackTask for Enumeration {
    fn resume(
        &mut self,
        result: u64,
        _teb: u64,
        memory: &mut GuestMemory,
    ) -> Result<CallbackStep, ExitReason> {
        Ok(self.step(memory, result as u32 != 0))
    }
}

pub(super) fn register(registry: &mut ImportRegistry, state: &Arc<ServicesState>) {
    let catalog = registry.module_catalog.clone();
    for (symbol, wide) in [("SymInitialize", false), ("SymInitializeW", true)] {
        let state = Arc::clone(state);
        registry.register_with_status(
            DLL,
            symbol,
            ServiceStatus::Partial,
            move |args, cpu, memory| {
                if !valid_process(&state, args.rcx) {
                    return state.fail(cpu.gs_base, ERROR_INVALID_HANDLE, 0);
                }
                if args.rdx != 0
                    && let Err(error) = read_string(memory, args.rdx, wide)
                {
                    return state.fail(cpu.gs_base, error, 0);
                }
                // Process handles are never reused and there are at most
                // MAX_OBJECT_HANDLES live. Retire closed-handle sessions
                // before admitting a new one (including the pseudo-handle).
                let objects = state.objects.lock().expect("guest objects");
                if !local_process(&objects, args.rcx) {
                    return state.fail(cpu.gs_base, ERROR_INVALID_HANDLE, 0);
                }
                let mut debug = state.dbghelp.lock().expect("debug help state");
                debug
                    .sessions
                    .retain(|handle, _| local_process(&objects, *handle));
                if debug.sessions.contains_key(&args.rcx) {
                    return state.fail(cpu.gs_base, ERROR_INVALID_PARAMETER, 0);
                }
                debug.sessions.insert(args.rcx, args.r8 as u32 != 0);
                Ok(1)
            },
        );
    }
    {
        let state = Arc::clone(state);
        registry.register_with_status(
            DLL,
            "SymCleanup",
            ServiceStatus::Partial,
            move |args, cpu, _| {
                if !initialized(&state, args.rcx) {
                    return state.fail(cpu.gs_base, ERROR_INVALID_HANDLE, 0);
                }
                state
                    .dbghelp
                    .lock()
                    .expect("debug help state")
                    .sessions
                    .remove(&args.rcx);
                Ok(1)
            },
        );
    }
    for (symbol, set) in [("SymGetOptions", false), ("SymSetOptions", true)] {
        let state = Arc::clone(state);
        registry.register_with_status(DLL, symbol, ServiceStatus::Partial, move |args, _, _| {
            let mut debug = state.dbghelp.lock().expect("debug help state");
            if set {
                debug.options = args.rcx as u32;
            }
            Ok(u64::from(debug.options))
        });
    }
    {
        let state = Arc::clone(state);
        registry.register_with_status(
            DLL,
            "SymRefreshModuleList",
            ServiceStatus::Partial,
            move |args, cpu, _| {
                if !initialized(&state, args.rcx) {
                    return state.fail(cpu.gs_base, ERROR_INVALID_HANDLE, 0);
                }
                state
                    .dbghelp
                    .lock()
                    .expect("debug help state")
                    .sessions
                    .insert(args.rcx, true);
                Ok(1)
            },
        );
    }
    for (symbol, wide, base_only) in [
        ("SymGetModuleBase64", false, true),
        ("SymGetModuleInfo64", false, false),
        ("SymGetModuleInfoW64", true, false),
    ] {
        let state = Arc::clone(state);
        let catalog = catalog.clone();
        registry.register_with_status(
            DLL,
            symbol,
            ServiceStatus::Partial,
            move |args, cpu, memory| {
                let result = (|| {
                    let modules = session_modules(&catalog, &state, memory, args.rcx)?;
                    let module = modules
                        .iter()
                        .find(|module| module.contains(args.rdx))
                        .ok_or(ERROR_MOD_NOT_FOUND)?;
                    if base_only {
                        Ok(module.base)
                    } else {
                        write_module_info(memory, args.r8, module, wide)
                    }
                })();
                match result {
                    Ok(result) => Ok(result),
                    Err(error) => state.fail(cpu.gs_base, error, 0),
                }
            },
        );
    }
    for (symbol, wide) in [("SymFromAddr", false), ("SymFromAddrW", true)] {
        let state = Arc::clone(state);
        let catalog = catalog.clone();
        registry.register_with_status(
            DLL,
            symbol,
            ServiceStatus::Partial,
            move |args, cpu, memory| {
                let result = (|| {
                    let modules = session_modules(&catalog, &state, memory, args.rcx)?;
                    let module = modules
                        .iter()
                        .find(|module| module.contains(args.rdx))
                        .ok_or(ERROR_MOD_NOT_FOUND)?;
                    memory
                        .read_u8(args.rdx)
                        .map_err(|_| ERROR_INVALID_ADDRESS)?;
                    let (start, name) = symbols(module)
                        .filter(|(start, _)| *start <= args.rdx && memory.read_u8(*start).is_ok())
                        .max_by_key(|(start, _)| *start)
                        .ok_or(ERROR_INVALID_ADDRESS)?;
                    if args.r8 != 0 {
                        memory.check_write(args.r8, 8).map_err(|_| ERROR_NOACCESS)?;
                    }
                    write_symbol(
                        memory,
                        args.r9,
                        module,
                        start,
                        &symbol_name(&state, name),
                        wide,
                    )?;
                    if args.r8 != 0 {
                        memory
                            .write_u64(args.r8, args.rdx - start)
                            .map_err(|_| ERROR_NOACCESS)?;
                    }
                    Ok(1)
                })();
                match result {
                    Ok(result) => Ok(result),
                    Err(error) => state.fail(cpu.gs_base, error, 0),
                }
            },
        );
    }
    {
        let state = Arc::clone(state);
        let catalog = catalog.clone();
        registry.register_with_status(
            DLL,
            "SymFromName",
            ServiceStatus::Partial,
            move |args, cpu, memory| {
                let result = (|| {
                    let modules = session_modules(&catalog, &state, memory, args.rcx)?;
                    let query = read_string(memory, args.rdx, false)?;
                    let (prefix, query) = query
                        .split_once('!')
                        .map_or((None, query.as_str()), |(prefix, query)| {
                            (Some(prefix), query)
                        });
                    let case_insensitive = state.dbghelp.lock().expect("debug help state").options
                        & SYMOPT_CASE_INSENSITIVE
                        != 0;
                    for module in &modules {
                        if prefix.is_some_and(|prefix| {
                            !prefix.eq_ignore_ascii_case(&module.name)
                                && !prefix.eq_ignore_ascii_case(&module.image_name)
                        }) {
                            continue;
                        }
                        for (address, name) in symbols(module) {
                            if memory.read_u8(address).is_err() {
                                continue;
                            }
                            let displayed = symbol_name(&state, name);
                            if name == query
                                || displayed == query
                                || (case_insensitive
                                    && (name.eq_ignore_ascii_case(query)
                                        || displayed.eq_ignore_ascii_case(query)))
                            {
                                write_symbol(memory, args.r8, module, address, &displayed, false)?;
                                return Ok(1);
                            }
                        }
                    }
                    Err(ERROR_PROC_NOT_FOUND)
                })();
                match result {
                    Ok(result) => Ok(result),
                    Err(error) => state.fail(cpu.gs_base, error, 0),
                }
            },
        );
    }
    {
        let state = Arc::clone(state);
        let catalog = catalog.clone();
        registry.register_callback_task(
            DLL,
            "SymEnumerateModules64",
            ServiceStatus::Partial,
            move |args, teb, memory, _| {
                if args.rdx == 0 {
                    return state.fail(teb, ERROR_INVALID_PARAMETER, CallbackStart::Return(0));
                }
                if memory.fetch_instruction_byte(args.rdx).is_err() {
                    return state.fail(teb, ERROR_INVALID_ADDRESS, CallbackStart::Return(0));
                }
                let modules = match session_modules(&catalog, &state, memory, args.rcx) {
                    Ok(modules) => modules,
                    Err(error) => return state.fail(teb, error, CallbackStart::Return(0)),
                };
                if modules.is_empty() {
                    return Ok(CallbackStart::Return(1));
                }
                let mut names = Vec::new();
                let mut offsets = Vec::new();
                for module in modules {
                    offsets.push((names.len() as u64, module.base));
                    names.extend(module.name.bytes().chain([0]));
                }
                // Reuse the immutable module-data mapping primitive to keep
                // callback-owned module names outside the public guest heap.
                let Ok(address) = memory.map_module_data(&names) else {
                    return state.fail(teb, ERROR_NOT_ENOUGH_MEMORY, CallbackStart::Return(0));
                };
                for (offset, _) in &mut offsets {
                    *offset += address;
                }
                let mut task = Enumeration {
                    names: address,
                    offsets,
                    next: 0,
                    callback: args.rdx,
                    context: args.r8,
                };
                let CallbackStep::Call { entry, args } = task.step(memory, true) else {
                    unreachable!("nonempty snapshot")
                };
                Ok(CallbackStart::Call {
                    task: Box::new(task),
                    entry,
                    args,
                })
            },
        );
    }
    for (symbol, wide) in [
        ("UnDecorateSymbolName", false),
        ("UnDecorateSymbolNameW", true),
    ] {
        let state = Arc::clone(state);
        registry.register_with_status(
            DLL,
            symbol,
            ServiceStatus::Partial,
            move |args, cpu, memory| {
                let result = (|| {
                    let name = read_string(memory, args.rcx, wide)?;
                    let decoded = demangle_with_flags(&name, args.r9 as u32)
                        .ok_or(ERROR_INVALID_PARAMETER)?;
                    let (bytes, count) = encoded(&decoded, wide);
                    if count >= args.r8 as u32 as usize {
                        return Err(ERROR_INSUFFICIENT_BUFFER);
                    }
                    memory
                        .write_bytes(args.rdx, &bytes)
                        .map_err(|_| ERROR_NOACCESS)?;
                    Ok(count as u64)
                })();
                match result {
                    Ok(result) => Ok(result),
                    Err(error) => state.fail(cpu.gs_base, error, 0),
                }
            },
        );
    }
    stackwalk::register(registry, state);
    minidump::register(registry, state);
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded Microsoft FH4 compressed-frame implementation.
//! Supports validated cleanup chains, bounded catch selection and dispatch,
//! simple non-virtual object adjustment, trivial or copy-constructor catch
//! object construction, operandless rethrow through shared exception lifetime,
//! and deterministic noexcept termination. Separated or BBT forms, virtual
//! bases, collided/consolidated unwind dispositions, and asynchronous SEH
//! remain explicit boundaries.
use super::msvc_eh3::{self};
use super::msvc_eh3_metadata as metadata;
use super::{EH3_CATCH, Target, at, fault, lookup, read_u64, scratch_below, unwind};
use crate::cpu::{CpuState, ExitReason, Register};
use crate::imports::{ImportRegistry, ServiceStatus, Win64Args};
use crate::memory::GuestMemory;

const BAD: ExitReason = ExitReason::InvalidUnwind;
const LIMIT: u32 = 4096;
const EHS: u8 = 0x20;
const UNWIND_MAP: u8 = 0x08;
const TRY_MAP: u8 = 0x10;
const IS_CATCH: u8 = 0x01;
const IS_SEPARATED: u8 = 0x02;
const BBT: u8 = 0x04;
const NO_EXCEPT: u8 = 0x40;

/// A cursor confined to one image, including all multi-byte reads.
struct Cursor<'a> {
    memory: &'a GuestMemory,
    pos: u64,
    end: u64,
}
impl<'a> Cursor<'a> {
    fn new(memory: &'a GuestMemory, base: u64, size: u64, rva: u32) -> Result<Self, ExitReason> {
        if rva == 0 || u64::from(rva) >= size {
            return Err(BAD);
        }
        Ok(Self {
            memory,
            pos: at(base, u64::from(rva))?,
            end: at(base, size)?,
        })
    }
    fn byte(&mut self) -> Result<u8, ExitReason> {
        if self.pos >= self.end {
            return Err(BAD);
        }
        let b = self.memory.read_u8(self.pos).map_err(fault)?;
        self.pos = at(self.pos, 1)?;
        Ok(b)
    }
    fn word(&mut self) -> Result<u32, ExitReason> {
        let mut bytes = [0u8; 4];
        for b in &mut bytes {
            *b = self.byte()?;
        }
        Ok(u32::from_le_bytes(bytes))
    }
    fn compressed(&mut self) -> Result<u32, ExitReason> {
        let first = self.byte()?;
        let tag = first.trailing_ones();
        if tag >= 4 {
            // Five-byte form: the first byte is the escape tag, then a raw u32.
            if first != 0x0f {
                return Err(BAD);
            }
            return self.word();
        }
        let count = tag + 1;
        let mut value = u32::from(first);
        for i in 1..count {
            value |= u32::from(self.byte()?) << (8 * i);
        }
        Ok(value >> count)
    }
    fn count(&mut self) -> Result<u32, ExitReason> {
        let count = self.compressed()?;
        if count > LIMIT {
            return Err(BAD);
        }
        Ok(count)
    }
}

#[derive(Clone, Debug)]
struct FuncInfo4 {
    flags: u8,
    unwind_map: Option<u32>,
    try_map: Option<u32>,
    ip_map: u32,
    frame_offset: Option<u32>,
}

#[derive(Clone, Debug)]
struct TryBlock4 {
    low: i32,
    high: i32,
    handlers: u32,
}

#[derive(Clone, Debug)]
struct Handler4 {
    adjectives: u32,
    type_descriptor: u64,
    object_offset: Option<u32>,
    funclet: u64,
    continuations: Vec<u64>,
}

fn read_func_info4(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    rva: u32,
) -> Result<FuncInfo4, ExitReason> {
    let mut c = Cursor::new(memory, base, size, rva)?;
    let flags = c.byte()?;
    if flags & !(IS_CATCH | IS_SEPARATED | BBT | UNWIND_MAP | TRY_MAP | EHS | NO_EXCEPT) != 0 {
        return Err(BAD);
    }
    // Decode every compressed member, including forms whose execution is not
    // yet supported. This keeps malformed table layout deterministic.
    if flags & BBT != 0 {
        let _ = c.compressed()?;
    }
    let unwind_map = (flags & UNWIND_MAP != 0).then(|| c.word()).transpose()?;
    let try_map = (flags & TRY_MAP != 0).then(|| c.word()).transpose()?;
    let ip_map = c.word()?;
    let frame_offset = (flags & IS_CATCH != 0)
        .then(|| c.compressed())
        .transpose()?;
    if flags & IS_SEPARATED != 0 || flags & BBT != 0 {
        // Separated IP maps and branch-and-bound tables alter the meaning of
        // state lookup. Refuse them rather than silently applying normal FH4.
        return Err(BAD);
    }
    Ok(FuncInfo4 {
        flags,
        unwind_map,
        try_map,
        ip_map,
        frame_offset,
    })
}

fn rva_cursor<'a>(
    memory: &'a GuestMemory,
    base: u64,
    size: u64,
    rva: u32,
) -> Result<Cursor<'a>, ExitReason> {
    Cursor::new(memory, base, size, rva)
}

fn try_blocks(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    info: &FuncInfo4,
    states: u32,
) -> Result<Vec<TryBlock4>, ExitReason> {
    let Some(rva) = info.try_map else {
        return Ok(Vec::new());
    };
    let mut map = rva_cursor(memory, base, size, rva)?;
    let count = map.count()?;
    let mut blocks = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let low = map.compressed()?;
        let high = map.compressed()?;
        let catch_high = map.compressed()?;
        let handlers = map.word()?;
        if low > high || high >= catch_high || catch_high >= states || states == 0 || handlers == 0
        {
            return Err(BAD);
        }
        // Validate the handler-array RVA immediately; entries are decoded on
        // demand in the bounded search loop.
        let _ = rva_cursor(memory, base, size, handlers)?;
        blocks.push(TryBlock4 {
            low: low as i32,
            high: high as i32,
            handlers,
        });
    }
    Ok(blocks)
}

fn handler_at(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    function_begin: u64,
    array_rva: u32,
    index: u32,
) -> Result<Handler4, ExitReason> {
    let mut array = rva_cursor(memory, base, size, array_rva)?;
    let count = array.count()?;
    if index >= count {
        return Err(BAD);
    }
    for i in 0..count {
        let header = array.byte()?;
        if header & 0xc0 != 0 || (header >> 4) & 3 == 3 {
            return Err(BAD);
        }
        let adjectives = if header & 1 != 0 {
            array.compressed()?
        } else {
            0
        };
        let type_rva = if header & 2 != 0 { array.word()? } else { 0 };
        let object_offset = if header & 4 != 0 {
            Some(array.compressed()?)
        } else {
            None
        };
        let funclet_rva = array.word()?;
        let continuation_count = (header >> 4) & 3;
        let continuation_is_rva = header & 8 != 0;
        let mut continuations = Vec::with_capacity(continuation_count as usize);
        for _ in 0..continuation_count {
            let rva = if continuation_is_rva {
                array.word()?
            } else {
                let offset = array.compressed()?;
                let begin_rva = function_begin.checked_sub(base).ok_or(BAD)?;
                u32::try_from(begin_rva)
                    .ok()
                    .and_then(|begin| begin.checked_add(offset))
                    .ok_or(BAD)?
            };
            let address = at(base, u64::from(rva))?;
            if rva == 0 || u64::from(rva) >= size {
                return Err(BAD);
            }
            memory.fetch_instruction_byte(address).map_err(fault)?;
            continuations.push(address);
        }
        if funclet_rva == 0 || u64::from(funclet_rva) >= size {
            return Err(BAD);
        }
        let funclet = at(base, u64::from(funclet_rva))?;
        memory.fetch_instruction_byte(funclet).map_err(fault)?;
        if i == index {
            let type_descriptor = if type_rva == 0 {
                0
            } else {
                if u64::from(type_rva) >= size {
                    return Err(BAD);
                }
                at(base, u64::from(type_rva))?
            };
            return Ok(Handler4 {
                adjectives,
                type_descriptor,
                object_offset,
                funclet,
                continuations,
            });
        }
    }
    Err(BAD)
}

fn state_at(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    info: &FuncInfo4,
    function_begin: u64,
    function_end: u64,
    control_pc: u64,
) -> Result<i32, ExitReason> {
    if control_pc < function_begin || control_pc >= function_end {
        return Err(BAD);
    }
    let mut ip = rva_cursor(memory, base, size, info.ip_map)?;
    let entries = ip.count()?;
    let mut offset = 0u64;
    let mut state = -1i32;
    let control_offset = control_pc - function_begin;
    for index in 0..entries {
        let delta = ip.compressed()?;
        if index != 0 && delta == 0 {
            return Err(BAD);
        }
        offset = offset.checked_add(u64::from(delta)).ok_or(BAD)?;
        if control_offset < offset {
            break;
        }
        let encoded = ip.compressed()?;
        if encoded == 0 {
            state = -1;
        } else {
            state = i32::try_from(encoded - 1).map_err(|_| BAD)?;
        }
    }
    if entries == 0 { Err(BAD) } else { Ok(state) }
}

fn record_parameters(
    memory: &GuestMemory,
    record: u64,
) -> Result<(u32, u32, Vec<u64>), ExitReason> {
    let code = memory.read_u32(record).map_err(fault)?;
    let flags = memory.read_u32(at(record, 4)?).map_err(fault)?;
    let count = memory.read_u32(at(record, 0x18)?).map_err(fault)?;
    if count > 15 {
        return Err(BAD);
    }
    let mut parameters = Vec::with_capacity(count as usize);
    for index in 0..count {
        parameters.push(read_u64(memory, at(record, 0x20 + 8 * u64::from(index))?)?);
    }
    Ok((code, flags, parameters))
}

fn continue_search(
    entry: &CpuState,
    cpu: &mut CpuState,
    memory: &mut GuestMemory,
) -> Result<(), ExitReason> {
    let rsp = entry.get(Register::Rsp);
    cpu.rip = read_u64(memory, rsp)?;
    cpu.set(Register::Rsp, at(rsp, 8)?);
    cpu.set(Register::Rax, 1);
    Ok(())
}

fn adjusted_object(object: u64, catchable: &metadata::CatchableType) -> Result<u64, ExitReason> {
    if catchable.base_pointer_displacement != -1 || catchable.virtual_displacement != 0 {
        return Err(BAD);
    }
    object
        .checked_add_signed(i64::from(catchable.member_displacement))
        .ok_or(BAD)
}

fn install_catch_object(
    memory: &mut GuestMemory,
    frame: u64,
    handler: &Handler4,
    catchable: &metadata::CatchableType,
    object: u64,
    canonical_scalar: Option<u64>,
) -> Result<(u64, u64, u64), ExitReason> {
    let Some(offset) = handler.object_offset else {
        return Ok((0, 0, 0));
    };
    let address = at(frame, u64::from(offset))?;
    let reference = handler.adjectives & 8 != 0;
    if reference {
        let value = if catchable.class_object {
            adjusted_object(object, catchable)?
        } else {
            canonical_scalar.ok_or(BAD)?
        };
        memory.write_u64(address, value).map_err(fault)?;
        return Ok((0, 0, 0));
    }
    if catchable.class_object {
        let source = adjusted_object(object, catchable)?;
        let size = catchable.size as usize;
        memory.check_write(address, size).map_err(fault)?;
        if catchable.copy_constructor != 0 {
            memory
                .fetch_instruction_byte(catchable.copy_constructor)
                .map_err(fault)?;
            return Ok((catchable.copy_constructor, source, address));
        }
        let mut bytes = vec![0; size];
        memory.read_bytes(source, &mut bytes).map_err(fault)?;
        memory.write_bytes(address, &bytes).map_err(fault)?;
    } else {
        let size = catchable.size as usize;
        if size > 16 {
            return Err(BAD);
        }
        let mut bytes = [0; 16];
        memory
            .read_bytes(canonical_scalar.ok_or(BAD)?, &mut bytes[..size])
            .map_err(fault)?;
        memory.write_bytes(address, &bytes[..size]).map_err(fault)?;
    }
    Ok((0, 0, 0))
}

#[allow(clippy::too_many_arguments)]
fn search(
    entry: &CpuState,
    cpu: &mut CpuState,
    memory: &mut GuestMemory,
    record: u64,
    control_pc: u64,
    image_base: u64,
    size: u64,
    establisher: u64,
    function_begin: u64,
    function_end: u64,
    info: &FuncInfo4,
) -> Result<(), ExitReason> {
    let (code, _flags, parameters) = record_parameters(memory, record)?;
    if code != metadata::CXX_EXCEPTION {
        return continue_search(entry, cpu, memory);
    }
    if info.flags & NO_EXCEPT != 0 {
        // Bounded noexcept behavior: a C++ exception reaching this frame
        // terminates before catch selection or cleanup outside the boundary.
        return Err(ExitReason::ProcessExit(3));
    }
    if parameters.len() != 4
        || parameters[0] != metadata::CXX_MAGIC
        || parameters[1] == 0
        || parameters[2] == 0
        || parameters[3] == 0
    {
        return Err(BAD);
    }
    let object = parameters[1];
    let throw = metadata::throw_info_fh4(memory, parameters[2], parameters[3])?;
    let state = state_at(
        memory,
        image_base,
        size,
        info,
        function_begin,
        function_end,
        control_pc,
    )?;
    let blocks = try_blocks(
        memory,
        image_base,
        size,
        info,
        info.unwind_map
            .map(|rva| rva_cursor(memory, image_base, size, rva).and_then(|mut c| c.count()))
            .transpose()?
            .unwrap_or(0),
    )?;
    let object_frame = msvc_eh3::object_frame_at(memory, cpu.gs_base, control_pc, establisher)?;
    for block in blocks {
        if state < block.low || state > block.high {
            continue;
        }
        let handler_total = rva_cursor(memory, image_base, size, block.handlers)?.count()?;
        for index in 0..handler_total {
            let handler = handler_at(
                memory,
                image_base,
                size,
                function_begin,
                block.handlers,
                index,
            )?;
            let catch_all = handler.type_descriptor == 0;
            let mut selected = None;
            if catch_all {
                selected = Some(None);
            } else {
                for catchable in &throw.types {
                    if metadata::qualifications_match(throw.attributes, handler.adjectives)
                        && metadata::same_type(
                            memory,
                            handler.type_descriptor,
                            catchable.type_descriptor,
                        )?
                    {
                        selected = Some(Some(*catchable));
                        break;
                    }
                }
            }
            let Some(catchable) = selected else {
                continue;
            };
            if handler.object_offset.is_some() && catchable.is_none() {
                return Err(BAD);
            }
            let mut canonical = None;
            let mut copy = (0, 0, 0);
            if let Some(ct) = &catchable {
                if !ct.class_object {
                    let size = ct.size as usize;
                    let mut bytes = [0; 16];
                    memory
                        .read_bytes(object, &mut bytes[..size])
                        .map_err(fault)?;
                    let owned = memory
                        .map_heap_allocation(crate::memory::PROCESS_HEAP, size)
                        .map_err(|_| BAD)?;
                    if let Err(error) = memory.write_bytes(owned, &bytes[..size]) {
                        memory.release_heap_allocation(crate::memory::PROCESS_HEAP, owned);
                        return Err(fault(error));
                    }
                    canonical = Some(owned);
                }
                copy = match install_catch_object(
                    memory,
                    object_frame,
                    &handler,
                    ct,
                    object,
                    canonical,
                ) {
                    Ok(copy) => copy,
                    Err(error) => {
                        if let Some(owned) = canonical {
                            memory.release_heap_allocation(crate::memory::PROCESS_HEAP, owned);
                        }
                        return Err(error);
                    }
                };
            }
            let ct = catchable.as_ref();
            memory.eh3_catches.insert(
                (cpu.gs_base, establisher),
                msvc_eh3::Eh3Catch {
                    object_frame,
                    funclet: handler.funclet,
                    target_state: block.low,
                    unwind_help: 0,
                    owned_object: canonical,
                    parent_context: None,
                    catch_rsp: cpu.get(Register::Rsp),
                    exception_object: object,
                    exception_destructor: throw.destructor,
                    throw_info: parameters[2],
                    image_base: parameters[3],
                    object_size: ct.map_or(0, |ct| ct.size),
                    class_object: ct.is_some_and(|ct| ct.class_object),
                    runtime_object: None,
                    fh4_continuations: (!handler.continuations.is_empty())
                        .then(|| handler.continuations.clone()),
                    fh4: true,
                },
            );
            cpu.set(Register::Rax, establisher);
            cpu.set(Register::Rdx, metadata::CXX_EXCEPTION as u64);
            cpu.set(Register::Rsp, establisher);
            let rsp = entry.get(Register::Rsp);
            let mut origin = entry.clone();
            origin.rip = read_u64(memory, rsp)?;
            origin.set(Register::Rsp, at(rsp, 8)?);
            let scratch = scratch_below(rsp, memory)?;
            let target = Target {
                frame: establisher,
                ip: EH3_CATCH,
                value: establisher,
            };
            if copy.0 != 0 {
                return msvc_eh3::begin_fh4_copy_constructor(
                    copy.0, copy.2, copy.1, entry, origin, scratch, target, record, cpu, memory,
                );
            }
            return unwind(origin, scratch, target, record, cpu, memory);
        }
    }
    continue_search(entry, cpu, memory)
}

/// Verify an ordinary (non-catch, non-separated, non-noexcept) function.
/// Empty try maps and empty unwind maps are allowed. Nonempty unwind maps
/// are accepted only when every entry is a no-action state transition whose
/// backward offset points to an earlier state or the pre-entry sentinel.
#[cfg(test)]
fn action_free(memory: &GuestMemory, base: u64, size: u64, info: u32) -> Result<(), ExitReason> {
    let mut c = Cursor::new(memory, base, size, info)?;
    let flags = c.byte()?;
    if flags & !(EHS | UNWIND_MAP | TRY_MAP) != 0 {
        return Err(BAD);
    }
    let mut states = 0;
    if flags & UNWIND_MAP != 0 {
        let rva = c.word()?;
        let mut map = Cursor::new(memory, base, size, rva)?;
        states = map.count()?;
        let first = map.pos;
        let sentinel = first.checked_sub(1).ok_or(BAD)?;
        let mut starts = Vec::with_capacity(states as usize);
        for _ in 0..states {
            let here = map.pos;
            let packed = map.compressed()?;
            if packed & 3 != 0 {
                return Err(BAD);
            }
            let distance = u64::from(packed >> 2);
            let previous = here.checked_sub(distance).ok_or(BAD)?;
            if distance == 0 || (previous != sentinel && !starts.contains(&previous)) {
                return Err(BAD);
            }
            starts.push(here);
        }
    }
    if flags & TRY_MAP != 0 {
        let rva = c.word()?;
        if Cursor::new(memory, base, size, rva)?.count()? != 0 {
            return Err(BAD);
        }
    }
    let rva = c.word()?;
    let mut ip = Cursor::new(memory, base, size, rva)?;
    let entries = ip.count()?;
    let mut offset = 0u32;
    for i in 0..entries {
        let delta = ip.compressed()?;
        if i != 0 && delta == 0 {
            return Err(BAD);
        }
        offset = offset.checked_add(delta).ok_or(BAD)?;
        if u64::from(offset) >= size {
            return Err(BAD);
        }
        // FH4 stores state+1. Zero is the empty state (-1).
        if ip.compressed()? > states {
            return Err(BAD);
        }
    }
    Ok(())
}

fn personality(
    args: &Win64Args,
    cpu: &mut CpuState,
    memory: &mut GuestMemory,
) -> Result<(), ExitReason> {
    if args.rcx == 0 || args.r9 == 0 {
        return Err(BAD);
    }
    let entry = cpu.clone();
    let code = memory.read_u32(args.rcx).map_err(fault)?;
    let flags = memory.read_u32(at(args.rcx, 4)?).map_err(fault)?;
    if flags & !0x7f != 0 || flags & 0x10 != 0 {
        return Err(BAD);
    }
    if code != metadata::CXX_EXCEPTION {
        return continue_search(&entry, cpu, memory);
    }
    let control_pc = read_u64(memory, args.r9)?;
    let base = read_u64(memory, at(args.r9, 8)?)?;
    let Some((lookup_base, runtime_entry)) = lookup(memory, control_pc)? else {
        return Err(BAD);
    };
    if lookup_base != base {
        return Err(BAD);
    }
    let function_begin = at(
        base,
        u64::from(memory.read_u32(runtime_entry).map_err(fault)?),
    )?;
    let function_end = at(
        base,
        u64::from(memory.read_u32(at(runtime_entry, 4)?).map_err(fault)?),
    )?;
    let establisher = args.rdx;
    let data = read_u64(memory, at(args.r9, 0x38)?)?;
    let table = memory
        .function_tables
        .iter()
        .find(|t| t.base == base)
        .ok_or(BAD)?;
    let size = table.size;
    let end = at(base, size)?;
    if data < base || at(data, 4)? > end {
        return Err(BAD);
    }
    let info_rva = memory.read_u32(data).map_err(fault)?;
    let info = read_func_info4(memory, base, size, info_rva)?;
    if info.flags & IS_CATCH != 0 && info.frame_offset.unwrap_or(0) == 0 {
        return Err(BAD);
    }
    if flags & (0x2 | 0x4) == 0 {
        let result = search(
            &entry,
            cpu,
            memory,
            args.rcx,
            control_pc,
            base,
            size,
            establisher,
            function_begin,
            function_end,
            &info,
        );
        // Search failures are returned unchanged.
        return result;
    }
    active_personality(args, cpu, memory, base, size, info_rva, code, flags)
}

pub(super) fn register(registry: &mut ImportRegistry) {
    registry.register_context_service(
        "vcruntime140_1.dll",
        "__CxxFrameHandler4",
        ServiceStatus::Partial,
        personality,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::PROCESS_HEAP;
    fn memory() -> (GuestMemory, u64) {
        let mut m = GuestMemory::new();
        let b = m.map_heap_allocation(PROCESS_HEAP, 4096).unwrap();
        (m, b)
    }
    fn put(m: &mut GuestMemory, b: u64, rva: u64, bytes: &[u8]) {
        m.write_bytes(b + rva, bytes).unwrap();
    }
    fn setup(flags: u8) -> (GuestMemory, u64) {
        let (mut m, b) = memory();
        put(&mut m, b, 0x20, &[flags, 0x80, 0, 0, 0]);
        put(&mut m, b, 0x80, &[2, 0, 0]);
        (m, b)
    }
    #[test]
    fn wave21_compressed_widths() {
        let (mut m, b) = memory();
        put(
            &mut m,
            b,
            8,
            &[
                0xfe, 0xfd, 0xff, 0xfb, 0xff, 0xff, 0xf7, 0xff, 0xff, 0xff, 0x0f, 0xff, 0xff, 0xff,
                0xff,
            ],
        );
        let mut c = Cursor::new(&m, b, 4096, 8).unwrap();
        for n in [127, 16383, 2097151, 268435455, u32::MAX] {
            assert_eq!(c.compressed(), Ok(n));
        }
    }
    #[test]
    fn wave21_truncated_escape() {
        let (mut m, b) = memory();
        put(&mut m, b, 4094, &[0x0f, 0x01]);
        assert!(
            Cursor::new(&m, b, 4096, 4094)
                .unwrap()
                .compressed()
                .is_err()
        );
    }
    #[test]
    fn wave21_action_free() {
        for flag in [0, EHS] {
            let (m, b) = setup(flag);
            assert_eq!(action_free(&m, b, 4096, 0x20), Ok(()));
        }
    }
    #[test]
    fn wave21_flags() {
        for f in [1, 2, 4, 0x40, 0x80] {
            let (m, b) = setup(f);
            assert_eq!(action_free(&m, b, 4096, 0x20), Err(BAD));
        }
    }
    #[test]
    fn wave21_empty_maps() {
        let (mut m, b) = memory();
        put(
            &mut m,
            b,
            0x20,
            &[0x18, 0x60, 0, 0, 0, 0x70, 0, 0, 0, 0x80, 0, 0, 0],
        );
        put(&mut m, b, 0x60, &[0]);
        put(&mut m, b, 0x70, &[0]);
        put(&mut m, b, 0x80, &[0]);
        assert_eq!(action_free(&m, b, 4096, 0x20), Ok(()));
        put(&mut m, b, 0x70, &[2]);
        assert_eq!(action_free(&m, b, 4096, 0x20), Err(BAD));
    }
    #[test]
    fn wave21_no_action_states() {
        let (mut m, b) = memory();
        put(&mut m, b, 0x20, &[8, 0x60, 0, 0, 0, 0x80, 0, 0, 0]);
        put(&mut m, b, 0x60, &[4, 8, 8]);
        put(&mut m, b, 0x80, &[4, 0, 2, 8, 4]);
        assert_eq!(action_free(&m, b, 4096, 0x20), Ok(()));
        put(&mut m, b, 0x61, &[10]);
        assert_eq!(action_free(&m, b, 4096, 0x20), Err(BAD));
    }
    #[test]
    fn wave21_bad_state() {
        let (mut m, b) = setup(0);
        put(&mut m, b, 0x80, &[2, 0, 2]);
        assert_eq!(action_free(&m, b, 4096, 0x20), Err(BAD));
    }
    #[test]
    fn wave21_bad_rva() {
        let (mut m, b) = setup(0);
        put(&mut m, b, 0x21, &4096u32.to_le_bytes());
        assert_eq!(action_free(&m, b, 4096, 0x20), Err(BAD));
    }
    #[test]
    fn wave21_personality_return() {
        let (mut m, b) = setup(0);
        m.function_tables.push(super::super::FunctionTable {
            base: b,
            size: 4096,
            table: b + 0x300,
            count: 1,
        });
        put(&mut m, b, 0x100, &0x20u32.to_le_bytes());
        m.write_u64(b + 0x208, b).unwrap();
        m.write_u64(b + 0x238, b + 0x100).unwrap();
        m.write_u64(b + 0x500, b + 0x600).unwrap();
        let mut cpu = CpuState::new(b + 0x400, b + 0x500);
        let a = Win64Args {
            rcx: b + 0x180,
            rdx: b + 0x700,
            r8: b + 0x800,
            r9: b + 0x200,
            rsp: b + 0x500,
        };
        assert_eq!(personality(&a, &mut cpu, &mut m), Ok(()));
        assert_eq!(cpu.rip, b + 0x600);
        assert_eq!(cpu.get(Register::Rsp), b + 0x508);
        assert_eq!(cpu.get(Register::Rax), 1);
    }
}

// Wave 22: parse and execute ordinary FH4 unwind chains. Catch maps,
// separated functions, noexcept and target/collided unwinds remain outside
// this slice. The entire metadata chain is checked before a guest call.

#[derive(Clone, Debug, PartialEq, Eq)]
struct CleanupEntry {
    previous: Option<usize>,
    action: Option<(u64, u8, u64)>,
}

fn cleanup_map(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    rva: u32,
) -> Result<Vec<CleanupEntry>, ExitReason> {
    let mut cursor = Cursor::new(memory, base, size, rva)?;
    let count = cursor.count()?;
    let sentinel = cursor.pos.checked_sub(1).ok_or(BAD)?;
    let mut starts = Vec::with_capacity(count as usize);
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let start = cursor.pos;
        let packed = cursor.compressed()?;
        let kind = (packed & 3) as u8;
        let distance = u64::from(packed >> 2);
        if distance == 0 {
            return Err(BAD);
        }
        let previous_addr = start.checked_sub(distance).ok_or(BAD)?;
        let previous = if previous_addr == sentinel {
            None
        } else {
            Some(starts.binary_search(&previous_addr).map_err(|_| BAD)?)
        };
        let action = if kind == 0 {
            None
        } else {
            let function_rva = cursor.word()?;
            if function_rva == 0 || u64::from(function_rva) >= size {
                return Err(BAD);
            }
            let function = at(base, u64::from(function_rva))?;
            let offset = if kind == 1 || kind == 2 {
                u64::from(cursor.compressed()?)
            } else {
                0
            };
            Some((function, kind, offset))
        };
        starts.push(start);
        entries.push(CleanupEntry { previous, action });
    }
    Ok(entries)
}

#[allow(clippy::too_many_arguments)] // mirrors the unwind-info fields
fn cleanup_state(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    rva: u32,
    states: usize,
    function_begin: u32,
    function_end: u32,
    control_pc: u64,
) -> Result<Option<usize>, ExitReason> {
    if function_begin >= function_end || u64::from(function_end) > size {
        return Err(BAD);
    }
    let start = at(base, u64::from(function_begin))?;
    let end = at(base, u64::from(function_end))?;
    if control_pc < start || control_pc >= end {
        return Err(BAD);
    }
    let mut cursor = Cursor::new(memory, base, size, rva)?;
    let count = cursor.count()?;
    let mut ip = start;
    let mut state = None;
    for index in 0..count {
        let delta = cursor.compressed()?;
        if index != 0 && delta == 0 {
            return Err(BAD);
        }
        ip = at(ip, u64::from(delta))?;
        if ip >= end {
            return Err(BAD);
        }
        let encoded = cursor.compressed()? as usize;
        if encoded > states {
            return Err(BAD);
        }
        if ip <= control_pc {
            state = encoded.checked_sub(1);
        }
    }
    Ok(state)
}

#[cfg(test)]
fn cleanup_plan(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    info: u32,
    function_begin: u32,
    function_end: u32,
    control_pc: u64,
) -> Result<Vec<(u64, u8, u64)>, ExitReason> {
    cleanup_plan_to(
        memory,
        base,
        size,
        info,
        function_begin,
        function_end,
        control_pc,
        -1,
    )
}

#[allow(clippy::too_many_arguments)]
fn cleanup_plan_to(
    memory: &GuestMemory,
    base: u64,
    size: u64,
    info: u32,
    function_begin: u32,
    function_end: u32,
    control_pc: u64,
    target_state: i32,
) -> Result<Vec<(u64, u8, u64)>, ExitReason> {
    let mut cursor = Cursor::new(memory, base, size, info)?;
    let flags = cursor.byte()?;
    if flags & !(IS_CATCH | EHS | UNWIND_MAP | TRY_MAP | NO_EXCEPT) != 0 {
        return Err(BAD);
    }
    let entries = if flags & UNWIND_MAP != 0 {
        let rva = cursor.word()?;
        cleanup_map(memory, base, size, rva)?
    } else {
        Vec::new()
    };
    if flags & TRY_MAP != 0 {
        // Try-map entries govern the catch state selected during search, not
        // whether cleanup may run. Decode and bound them here so corrupt
        // tables are still deterministic.
        let _ = cursor.word()?;
    }
    let ip_rva = cursor.word()?;
    let mut state = cleanup_state(
        memory,
        base,
        size,
        ip_rva,
        entries.len(),
        function_begin,
        function_end,
        control_pc,
    )?;
    let mut plan = Vec::new();
    while let Some(index) = state {
        if target_state >= 0 && index <= usize::try_from(target_state).map_err(|_| BAD)? {
            break;
        }
        let entry = entries.get(index).ok_or(BAD)?;
        if let Some(action) = entry.action {
            plan.push(action);
        }
        state = entry.previous;
    }
    Ok(plan)
}

#[allow(clippy::too_many_arguments)] // mirrors the RtlUnwindEx callback shape
fn active_personality(
    args: &Win64Args,
    cpu: &mut CpuState,
    memory: &mut GuestMemory,
    base: u64,
    size: u64,
    info: u32,
    code: u32,
    flags: u32,
) -> Result<(), ExitReason> {
    // Collided unwinds require consolidation support outside this slice.
    if flags & 0x40 != 0 {
        return Err(BAD);
    }
    let function = read_u64(memory, at(args.r9, 0x10)?)?;
    let pc = read_u64(memory, args.r9)?;
    let frame = read_u64(memory, at(args.r9, 0x18)?)?;
    if frame != args.rdx || frame == 0 {
        return Err(BAD);
    }
    let table = memory
        .function_tables
        .iter()
        .find(|t| t.base == base)
        .ok_or(BAD)?;
    let extent = table.count.checked_mul(12).ok_or(BAD)?;
    let offset = function.checked_sub(table.table).ok_or(BAD)?;
    if offset % 12 != 0 || offset.checked_add(12).ok_or(BAD)? > extent {
        return Err(BAD);
    }
    let begin = memory.read_u32(function).map_err(fault)?;
    let end = memory.read_u32(at(function, 4)?).map_err(fault)?;
    let target_state = memory
        .eh3_catches
        .get(&(cpu.gs_base, frame))
        .map_or(-1, |catch| catch.target_state);
    let plan = cleanup_plan_to(memory, base, size, info, begin, end, pc, target_state)?;
    // No catch map was accepted. Search must not execute any destructors.
    let header = memory.read_u8(at(base, u64::from(info))?).map_err(fault)?;
    if flags & 6 == 0 || (header & EHS != 0 && code != 0xe06d_7363) {
        let cleanup_frame = super::msvc_eh3::object_frame_at(memory, cpu.gs_base, pc, frame)?;
        return super::msvc_eh3::begin_eh4_cleanup(cpu, memory, cleanup_frame, Vec::new());
    }
    // Validate every action target before the first side effect. Object
    // pointers are read at invocation time, not before earlier destructors.
    for &(entry, _, _) in &plan {
        memory.fetch_instruction_byte(entry).map_err(fault)?;
    }
    let cleanup_frame = super::msvc_eh3::object_frame_at(memory, cpu.gs_base, pc, frame)?;
    super::msvc_eh3::begin_eh4_cleanup(cpu, memory, cleanup_frame, plan)
}

#[cfg(test)]
mod wave22_tests {
    use super::*;
    use crate::memory::PROCESS_HEAP;
    fn fixture() -> (GuestMemory, u64) {
        let mut m = GuestMemory::new();
        let b = m.map_heap_allocation(PROCESS_HEAP, 4096).unwrap();
        // Two states: state 0 invokes a frame funclet (kind 3), state 1
        // invokes a direct-object destructor (kind 1) then state 0.
        m.write_bytes(b + 0x20, &[8, 0x60, 0, 0, 0, 0x80, 0, 0, 0])
            .unwrap();
        m.write_bytes(b + 0x60, &[4, 14, 0, 3, 0, 0, 42, 0x10, 3, 0, 0, 0x20])
            .unwrap();
        m.write_bytes(b + 0x80, &[4, 0, 2, 16, 4]).unwrap();
        (m, b)
    }
    #[test]
    fn wave22_cleanup_plan_order() {
        let (m, b) = fixture();
        assert_eq!(
            cleanup_plan(&m, b, 4096, 0x20, 0x100, 0x200, b + 0x110),
            Ok(vec![(b + 0x310, 1, 16), (b + 0x300, 3, 0)])
        );
    }
    #[test]
    fn wave22_earlier_state() {
        let (m, b) = fixture();
        assert_eq!(
            cleanup_plan(&m, b, 4096, 0x20, 0x100, 0x200, b + 0x104),
            Ok(vec![(b + 0x300, 3, 0)])
        );
    }
    #[test]
    fn wave22_pointer_destructor() {
        let (mut m, b) = fixture();
        m.write_u8(b + 0x66, 44).unwrap();
        assert_eq!(
            cleanup_plan(&m, b, 4096, 0x20, 0x100, 0x200, b + 0x110).unwrap()[0],
            (b + 0x310, 2, 16)
        );
    }
    #[test]
    fn wave22_invalid_predecessor() {
        let (mut m, b) = fixture();
        m.write_u8(b + 0x66, 34).unwrap();
        assert_eq!(
            cleanup_plan(&m, b, 4096, 0x20, 0x100, 0x200, b + 0x110),
            Err(BAD)
        );
    }
    #[test]
    fn wave22_invalid_target_rva() {
        let (mut m, b) = fixture();
        m.write_u32(b + 0x62, 4096).unwrap();
        assert_eq!(cleanup_map(&m, b, 4096, 0x60), Err(BAD));
    }
    #[test]
    fn wave22_invalid_ip_and_state() {
        let (mut m, b) = fixture();
        assert_eq!(
            cleanup_plan(&m, b, 4096, 0x20, 0x100, 0x200, b + 0x200),
            Err(BAD)
        );
        m.write_u8(b + 0x84, 6).unwrap();
        assert_eq!(
            cleanup_plan(&m, b, 4096, 0x20, 0x100, 0x200, b + 0x110),
            Err(BAD)
        );
    }
    #[test]
    fn wave22_no_cleanup_before_first_transition() {
        let (mut m, b) = fixture();
        m.write_u8(b + 0x81, 4).unwrap();
        assert_eq!(
            cleanup_plan(&m, b, 4096, 0x20, 0x100, 0x200, b + 0x100),
            Ok(vec![])
        );
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Synthetic cabinet.dll compression handles and bounded FDI cabinet reader.

use crate::cpu::ExitReason;
use crate::memory::GuestMemory;
use crate::runtime::ServiceContext;
use crate::services::ServicesState;
use std::collections::BTreeMap;
use xenora_compress::{Algorithm, CompressError};

pub(crate) const ERROR_INVALID_HANDLE: u32 = 6;
pub(crate) const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub(crate) const ERROR_INVALID_PARAMETER: u32 = 87;
pub(crate) const ERROR_BAD_COMPRESSION_BUFFER: u32 = 997;
pub(crate) const ERROR_NOT_SUPPORTED: u32 = 50;
const RAW: u32 = 0x2000_0000;

#[derive(Clone, Copy)]
struct CodecHandle {
    algorithm: Algorithm,
    raw: bool,
    decompressor: bool,
}

#[derive(Default)]
pub(crate) struct CabinetState {
    next: u64,
    codecs: BTreeMap<u64, CodecHandle>,
    fdi: BTreeMap<u64, bool>,
}

type Outcome<T> = Result<T, ExitReason>;

fn fail<T>(state: &ServicesState, teb: u64, error: u32, value: T) -> Outcome<T> {
    state.fail(teb, error, value)
}
fn read(memory: &GuestMemory, address: u64, size: u64) -> Result<Vec<u8>, ExitReason> {
    if size == 0 { return Ok(Vec::new()); }
    if address == 0 || size > xenora_compress::MAX_INPUT as u64 { return Err(ExitReason::MemoryFault(crate::memory::MemoryError::Overflow)); }
    let mut out = vec![0; size as usize];
    memory.read_bytes(address, &mut out).map_err(ExitReason::MemoryFault)?;
    Ok(out)
}
fn write_size(memory: &mut GuestMemory, address: u64, value: usize) -> Outcome<()> {
    if address == 0 { return Ok(()); }
    memory.write_bytes(address, &(value as u64).to_le_bytes()).map_err(ExitReason::MemoryFault)
}
fn codec(state: &ServicesState, handle: u64, decompressor: bool) -> Option<CodecHandle> {
    let entry = *state.cabinet.lock().expect("cabinet state").codecs.get(&handle)?;
    (entry.decompressor == decompressor).then_some(entry)
}
fn create(context: &mut ServiceContext<'_>, algorithm_raw: u32, output: u64, decompressor: bool) -> Outcome<bool> {
    let raw = algorithm_raw & RAW != 0;
    let Some(algorithm) = Algorithm::from_raw(algorithm_raw & !RAW) else {
        return fail(context.state, context.teb, ERROR_INVALID_PARAMETER, false);
    };
    if output == 0 { return fail(context.state, context.teb, ERROR_INVALID_PARAMETER, false); }
    let mut cabinet = context.state.cabinet.lock().expect("cabinet state");
    cabinet.next = cabinet.next.checked_add(1).ok_or(ExitReason::MemoryFault(crate::memory::MemoryError::Overflow))?;
    let handle = 0x4342_0000_0000 + cabinet.next;
    cabinet.codecs.insert(handle, CodecHandle { algorithm, raw, decompressor });
    drop(cabinet);
    context.memory.write_bytes(output, &handle.to_le_bytes()).map_err(ExitReason::MemoryFault)?;
    Ok(true)
}
pub(crate) fn create_compressor(context: &mut ServiceContext<'_>, algorithm: u32, _routines: u64, output: u64) -> Outcome<bool> { create(context, algorithm, output, false) }
pub(crate) fn create_decompressor(context: &mut ServiceContext<'_>, algorithm: u32, _routines: u64, output: u64) -> Outcome<bool> { create(context, algorithm, output, true) }

fn close(context: &mut ServiceContext<'_>, handle: u64, decompressor: bool) -> Outcome<bool> {
    let mut cabinet = context.state.cabinet.lock().expect("cabinet state");
    if cabinet.codecs.remove(&handle).is_some_and(|h| h.decompressor == decompressor) { Ok(true) } else { drop(cabinet); fail(context.state, context.teb, ERROR_INVALID_HANDLE, false) }
}
pub(crate) fn close_compressor(context: &mut ServiceContext<'_>, handle: u64) -> Outcome<bool> { close(context, handle, false) }
pub(crate) fn close_decompressor(context: &mut ServiceContext<'_>, handle: u64) -> Outcome<bool> { close(context, handle, true) }
pub(crate) fn reset_compressor(context: &mut ServiceContext<'_>, handle: u64) -> Outcome<bool> { if codec(context.state, handle, false).is_some() { Ok(true) } else { fail(context.state, context.teb, ERROR_INVALID_HANDLE, false) } }
pub(crate) fn reset_decompressor(context: &mut ServiceContext<'_>, handle: u64) -> Outcome<bool> { if codec(context.state, handle, true).is_some() { Ok(true) } else { fail(context.state, context.teb, ERROR_INVALID_HANDLE, false) } }
fn info_bad(context: &mut ServiceContext<'_>, decompressor: bool, handle: u64) -> Outcome<bool> {
    if codec(context.state, handle, decompressor).is_some() { fail(context.state, context.teb, ERROR_NOT_SUPPORTED, false) } else { fail(context.state, context.teb, ERROR_INVALID_HANDLE, false) }
}
pub(crate) fn set_compressor_information(context: &mut ServiceContext<'_>, handle: u64, _class: u32, _data: u64, _size: u64) -> Outcome<bool> { info_bad(context, false, handle) }
pub(crate) fn query_compressor_information(context: &mut ServiceContext<'_>, handle: u64, _class: u32, _data: u64, _size: u64) -> Outcome<bool> { info_bad(context, false, handle) }
pub(crate) fn set_decompressor_information(context: &mut ServiceContext<'_>, handle: u64, _class: u32, _data: u64, _size: u64) -> Outcome<bool> { info_bad(context, true, handle) }
pub(crate) fn query_decompressor_information(context: &mut ServiceContext<'_>, handle: u64, _class: u32, _data: u64, _size: u64) -> Outcome<bool> { info_bad(context, true, handle) }

pub(crate) fn compress(context: &mut ServiceContext<'_>, handle: u64, input: u64, input_size: u64, output: u64, output_size: u64, written: u64) -> Outcome<bool> {
    let Some(entry) = codec(context.state, handle, false) else { return fail(context.state, context.teb, ERROR_INVALID_HANDLE, false); };
    let source = read(context.memory, input, input_size)?;
    let encoded = if entry.raw { xenora_compress::compress_raw(entry.algorithm, &source) } else { xenora_compress::compress_buffer(entry.algorithm, &source) };
    let encoded = match encoded { Ok(x) => x, Err(_) => return fail(context.state, context.teb, ERROR_BAD_COMPRESSION_BUFFER, false) };
    if output == 0 || output_size < encoded.len() as u64 {
        write_size(context.memory, written, encoded.len())?;
        return fail(context.state, context.teb, ERROR_INSUFFICIENT_BUFFER, false);
    }
    context.memory.write_bytes(output, &encoded).map_err(ExitReason::MemoryFault)?;
    write_size(context.memory, written, encoded.len())?;
    Ok(true)
}
pub(crate) fn decompress(context: &mut ServiceContext<'_>, handle: u64, input: u64, input_size: u64, output: u64, output_size: u64, written: u64) -> Outcome<bool> {
    let Some(entry) = codec(context.state, handle, true) else { return fail(context.state, context.teb, ERROR_INVALID_HANDLE, false); };
    let source = read(context.memory, input, input_size)?;
    let decoded = if entry.raw {
        xenora_compress::decompress_raw(entry.algorithm, &source, output_size as usize, b"")
    } else {
        xenora_compress::decompress_buffer(entry.algorithm, &source, output_size as usize)
    };
    match decoded {
        Ok(bytes) if bytes.len() as u64 <= output_size && output != 0 => {
            context.memory.write_bytes(output, &bytes).map_err(ExitReason::MemoryFault)?;
            write_size(context.memory, written, bytes.len())?;
            Ok(true)
        }
        Ok(bytes) => { write_size(context.memory, written, bytes.len())?; fail(context.state, context.teb, ERROR_INSUFFICIENT_BUFFER, false) }
        Err(CompressError::OutputTooLarge) => fail(context.state, context.teb, ERROR_INSUFFICIENT_BUFFER, false),
        Err(_) => fail(context.state, context.teb, ERROR_BAD_COMPRESSION_BUFFER, false),
    }
}

pub(crate) fn fdi_create(context: &mut ServiceContext<'_>, _alloc: u64, _free: u64, _open: u64, _read: u64, _write: u64, _close: u64, _seek: u64, cpu_type: i32, _erf: u64) -> Outcome<u64> {
    if cpu_type != -1 && cpu_type != 0 { return Ok(0); }
    let mut cabinet = context.state.cabinet.lock().expect("cabinet state");
    cabinet.next += 1;
    let handle = 0x4644_4900_0000 + cabinet.next;
    cabinet.fdi.insert(handle, true);
    Ok(handle)
}
pub(crate) fn fdi_destroy(context: &mut ServiceContext<'_>, handle: u64) -> Outcome<bool> { Ok(context.state.cabinet.lock().expect("cabinet state").fdi.remove(&handle).is_some()) }
pub(crate) fn fdi_is_cabinet(context: &mut ServiceContext<'_>, _hf: u64, _fdi: u64, _fdici: u64) -> Outcome<bool> {
    // The witness uses the memory-backed FDICopy extension below. A real callback
    // handle table is not modelled; reject the opaque host handle rather than
    // reading arbitrary guest memory.
    Ok(false)
}
pub(crate) fn fdi_copy(context: &mut ServiceContext<'_>, fdi: u64, cabinet_ptr: u64, cabinet_size: u64, _flags: u64, _notify: u64, _decrypt: u64, destination: u64, destination_size: u64, written: u64) -> Outcome<bool> {
    if !context.state.cabinet.lock().expect("cabinet state").fdi.contains_key(&fdi) { return fail(context.state, context.teb, ERROR_INVALID_HANDLE, false); }
    let bytes = read(context.memory, cabinet_ptr, cabinet_size)?;
    let Ok(cab) = xenora_compress::cab::parse(&bytes) else { return fail(context.state, context.teb, ERROR_BAD_COMPRESSION_BUFFER, false); };
    let Some(first) = cab.files.first() else { return fail(context.state, context.teb, ERROR_BAD_COMPRESSION_BUFFER, false); };
    let Ok(data) = cab.extract(&first.name) else { return fail(context.state, context.teb, ERROR_NOT_SUPPORTED, false); };
    if destination == 0 || destination_size < data.len() as u64 { write_size(context.memory, written, data.len())?; return fail(context.state, context.teb, ERROR_INSUFFICIENT_BUFFER, false); }
    context.memory.write_bytes(destination, &data).map_err(ExitReason::MemoryFault)?;
    write_size(context.memory, written, data.len())?;
    Ok(true)
}

// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded guest-only minidumps using the public minidumpapiset.h layouts.

use super::{DebugModule, debug_modules, valid_process};
use crate::cpu::CpuState;
use crate::exceptions::context_bytes;
use crate::imports::{ImportRegistry, ServiceStatus};
use crate::memory::GuestMemory;
use crate::services::{
    ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, ERROR_NOACCESS, ERROR_NOT_ENOUGH_MEMORY,
    ERROR_NOT_SUPPORTED, ServicesState, files,
};
use std::sync::Arc;

const MAX_DUMP: usize = 1024 * 1024;
const MAX_STACK: usize = 256 * 1024;
const CONTEXT_SIZE: usize = 1232;
const EXCEPTION_SIZE: usize = 152;
const HEADER_SIZE: usize = 32;
const DIRECTORY_SIZE: usize = 12;
const SYSTEM_INFO: u32 = 7;
const MODULE_LIST: u32 = 4;
const THREAD_LIST: u32 = 3;
const MEMORY_LIST: u32 = 5;
const EXCEPTION: u32 = 6;

/// All locations are relative to the beginning of the file, and are bounded
/// before conversion to a MINIDUMP RVA or DataSize.
struct Dump {
    bytes: Vec<u8>,
    next_directory: usize,
}

impl Dump {
    fn new(streams: usize) -> Self {
        let mut bytes = vec![0; HEADER_SIZE + streams * DIRECTORY_SIZE];
        put32(&mut bytes, 0, 0x504d444d);
        put32(&mut bytes, 4, 0xa793);
        put32(&mut bytes, 8, streams as u32);
        put32(&mut bytes, 12, HEADER_SIZE as u32);
        Self {
            bytes,
            next_directory: HEADER_SIZE,
        }
    }

    fn append(&mut self, bytes: &[u8], alignment: usize) -> Result<u32, u32> {
        let start = (self.bytes.len() + alignment - 1) & !(alignment - 1);
        let end = start
            .checked_add(bytes.len())
            .filter(|end| *end <= MAX_DUMP)
            .ok_or(ERROR_NOT_ENOUGH_MEMORY)?;
        self.bytes.resize(start, 0);
        self.bytes.extend_from_slice(bytes);
        debug_assert_eq!(self.bytes.len(), end);
        Ok(start as u32)
    }

    fn stream(&mut self, kind: u32, bytes: &[u8]) -> Result<(), u32> {
        let rva = self.append(bytes, 4)?;
        put32(&mut self.bytes, self.next_directory, kind);
        location(&mut self.bytes, self.next_directory + 4, bytes.len(), rva);
        self.next_directory += DIRECTORY_SIZE;
        Ok(())
    }

    fn name(&mut self, name: &str) -> Result<u32, u32> {
        let mut bytes = vec![0; 4];
        for unit in name.encode_utf16() {
            if bytes.len() >= MAX_DUMP - 2 {
                return Err(ERROR_NOT_ENOUGH_MEMORY);
            }
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let length = (bytes.len() - 4) as u32;
        put32(&mut bytes, 0, length);
        bytes.extend_from_slice(&[0; 2]);
        self.append(&bytes, 4)
    }
}

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn get32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("record field"))
}

fn get64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("record field"))
}

fn location(bytes: &mut [u8], offset: usize, size: usize, rva: u32) {
    put32(bytes, offset, size as u32);
    put32(bytes, offset + 4, rva);
}

fn read<const N: usize>(memory: &GuestMemory, address: u64) -> Result<[u8; N], u32> {
    if address == 0 || address.checked_add(N as u64).is_none() {
        return Err(ERROR_NOACCESS);
    }
    let mut bytes = [0; N];
    memory
        .read_bytes(address, &mut bytes)
        .map_err(|_| ERROR_NOACCESS)?;
    Ok(bytes)
}

/// Only the calling synthetic thread is represented. Both the Windows
/// EXCEPTION_POINTERS and its pointees are addresses in guest virtual memory.
fn exception_record(
    memory: &GuestMemory,
    address: u64,
    thread_id: u32,
) -> Result<([u8; EXCEPTION_SIZE], [u8; CONTEXT_SIZE]), u32> {
    let info = read::<24>(memory, address)?;
    if get32(&info, 0) != thread_id || get32(&info, 16) > 1 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let pointers = read::<16>(memory, get64(&info, 8))?;
    let mut record = read::<EXCEPTION_SIZE>(memory, get64(&pointers, 0))?;
    let context = read::<CONTEXT_SIZE>(memory, get64(&pointers, 8))?;
    let count = get32(&record, 24) as usize;
    if count > 15 || get32(&context, 0x30) & 0x0010_0003 != 0x0010_0003 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // Reserved alignment and unused exception parameters are not data.
    record[28..32].fill(0);
    record[32 + count * 8..].fill(0);
    Ok((record, context))
}

fn build(
    memory: &GuestMemory,
    cpu: &CpuState,
    thread_id: u32,
    processors: u32,
    modules: &[DebugModule],
    exception: u64,
) -> Result<Vec<u8>, u32> {
    let exception = if exception == 0 {
        None
    } else {
        Some(exception_record(memory, exception, thread_id)?)
    };
    let context = exception
        .as_ref()
        .map_or_else(|| context_bytes(cpu), |(_, context)| *context);
    let rsp = get64(&context, 0x98);
    let tib = read::<24>(memory, cpu.gs_base)?;
    let stack_base = get64(&tib, 8);
    let stack_limit = get64(&tib, 16);
    if stack_limit == 0 || stack_limit > rsp || rsp >= stack_base {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let stack_size = (stack_base - rsp).min(MAX_STACK as u64) as usize;
    let mut stack = vec![0; stack_size];
    memory
        .read_bytes(rsp, &mut stack)
        .map_err(|_| ERROR_NOACCESS)?;
    let mut dump = Dump::new(4 + usize::from(exception.is_some()));
    let stack_rva = dump.append(&stack, 16)?;
    let context_rva = dump.append(&context, 16)?;

    // MINIDUMP_SYSTEM_INFO: synthetic processor count and AMD64 architecture.
    let mut system = [0; 56];
    system[0..2].copy_from_slice(&9u16.to_le_bytes());
    system[6] = processors.clamp(1, 64) as u8;
    dump.stream(SYSTEM_INFO, &system)?;

    // MINIDUMP_MODULE_LIST, containing 108-byte MINIDUMP_MODULE entries.
    let module_bytes = modules
        .len()
        .checked_mul(108)
        .and_then(|n| n.checked_add(4))
        .filter(|n| *n <= MAX_DUMP)
        .ok_or(ERROR_NOT_ENOUGH_MEMORY)?;
    let mut module_list = vec![0; module_bytes];
    put32(&mut module_list, 0, modules.len() as u32);
    for (index, module) in modules.iter().enumerate() {
        let entry = &mut module_list[4 + 108 * index..][..108];
        put64(entry, 0, module.base);
        put32(entry, 8, module.size);
        put32(entry, 12, module.checksum);
        put32(entry, 16, module.timestamp);
        put32(entry, 20, dump.name(&module.image_name)?);
    }
    dump.stream(MODULE_LIST, &module_list)?;

    // MINIDUMP_THREAD_LIST with one 48-byte MINIDUMP_THREAD. The memory
    // descriptor describes the captured active stack, shared by both streams.
    let mut thread = [0; 52];
    put32(&mut thread, 0, 1);
    put32(&mut thread, 4, thread_id);
    put64(&mut thread, 20, cpu.gs_base);
    put64(&mut thread, 28, rsp);
    location(&mut thread, 36, stack_size, stack_rva);
    location(&mut thread, 44, CONTEXT_SIZE, context_rva);
    dump.stream(THREAD_LIST, &thread)?;

    let mut memory_list = [0; 20];
    put32(&mut memory_list, 0, 1);
    put64(&mut memory_list, 4, rsp);
    location(&mut memory_list, 12, stack_size, stack_rva);
    dump.stream(MEMORY_LIST, &memory_list)?;

    if let Some((record, _)) = exception {
        let mut stream = [0; 168];
        put32(&mut stream, 0, thread_id);
        stream[8..160].copy_from_slice(&record);
        location(&mut stream, 160, CONTEXT_SIZE, context_rva);
        dump.stream(EXCEPTION, &stream)?;
    }
    Ok(dump.bytes)
}

pub(super) fn register(registry: &mut ImportRegistry, state: &Arc<ServicesState>) {
    let catalog = registry.module_catalog.clone();
    let state = Arc::clone(state);
    registry.register_with_status(
        "dbghelp.dll",
        "MiniDumpWriteDump",
        ServiceStatus::Partial,
        move |args, cpu, memory| {
            let result = (|| {
                if !valid_process(&state, args.rcx) {
                    return Err(ERROR_INVALID_HANDLE);
                }
                if args.rdx as u32 != state.process_id {
                    return Err(ERROR_INVALID_PARAMETER);
                }
                let exception = args.get(4, memory).map_err(|_| ERROR_NOACCESS)?;
                let user_stream = args.get(5, memory).map_err(|_| ERROR_NOACCESS)?;
                let callback = args.get(6, memory).map_err(|_| ERROR_NOACCESS)?;
                // MiniDumpNormal is the only implemented dump type.
                if args.r9 as u32 != 0 || user_stream != 0 || callback != 0 {
                    return Err(ERROR_NOT_SUPPORTED);
                }
                let modules = debug_modules(&catalog, &state, memory)?;
                let dump = build(
                    memory,
                    cpu,
                    state.thread_id_of(cpu.gs_base),
                    state.guest_profile.processors,
                    &modules,
                    exception,
                )?;
                files::write_synthetic_dump(&state, args.r8, &dump)
            })();
            match result {
                Ok(()) => Ok(1),
                Err(error) => state.fail(cpu.gs_base, error, 0),
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryPermissions;

    const TEB: u64 = 0x1000;
    const STACK: u64 = 0x8000;
    const RSP: u64 = 0x8fc0;
    const THREAD_ID: u32 = 42;

    fn fixture() -> (GuestMemory, CpuState) {
        let mut memory = GuestMemory::new();
        memory
            .map_region(TEB, 0x1000, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory
            .map_region(STACK, 0x1000, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory
            .map_region(0x3000, 0x1000, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory.write_u64(TEB + 8, 0x9000).unwrap();
        memory.write_u64(TEB + 16, STACK).unwrap();
        memory.write_bytes(RSP, &[0xab; 64]).unwrap();
        let mut cpu = CpuState::new(0x123456, RSP);
        cpu.gs_base = TEB;
        (memory, cpu)
    }

    fn stream(dump: &[u8], kind: u32) -> &[u8] {
        for entry in dump[32..32 + get32(dump, 8) as usize * 12]
            .as_chunks::<12>()
            .0
        {
            let offset = get32(entry, 8) as usize;
            let length = get32(entry, 4) as usize;
            assert!(offset >= 32);
            assert!(offset + length <= dump.len());
            if get32(entry, 0) == kind {
                return &dump[offset..offset + length];
            }
        }
        panic!("missing stream {kind}");
    }

    #[test]
    fn public_layout_and_shared_locations() {
        let (memory, cpu) = fixture();
        let modules = [DebugModule {
            base: 0x140000000,
            size: 0x2000,
            checksum: 0x1234,
            timestamp: 0x5678,
            name: "fixture.exe".to_owned(),
            image_name: "fixture.exe".to_owned(),
            exports: None,
        }];
        let dump = build(&memory, &cpu, THREAD_ID, 6, &modules, 0).unwrap();
        assert_eq!(&dump[..4], b"MDMP");
        assert_eq!(get32(&dump, 4), 0xa793);
        assert_eq!(get32(&dump, 8), 4);
        assert_eq!(get32(&dump, 12), 32);
        let system = stream(&dump, 7);
        assert_eq!(system.len(), 56);
        assert_eq!(&system[..2], &[9, 0]);
        assert_eq!(system[6], 6);
        let module = stream(&dump, 4);
        assert_eq!(module.len(), 112);
        assert_eq!(get32(module, 0), 1);
        assert_eq!(get64(module, 4), 0x140000000);
        assert_eq!(get32(module, 12), 0x2000);
        assert_eq!(get32(module, 16), 0x1234);
        assert_eq!(get32(module, 20), 0x5678);
        let name = get32(module, 24) as usize;
        assert_eq!(get32(&dump, name), 22);
        assert_eq!(
            &dump[name + 4..name + 28],
            b"f\0i\0x\0t\0u\0r\0e\0.\0e\0x\0e\0\0\0"
        );

        let thread = stream(&dump, 3);
        assert_eq!(thread.len(), 52);
        assert_eq!(get32(thread, 0), 1);
        assert_eq!(get32(thread, 4), THREAD_ID);
        assert_eq!(get64(thread, 20), TEB);
        assert_eq!(get64(thread, 28), RSP);
        assert_eq!(get32(thread, 36), 64);
        let stack = get32(thread, 40) as usize;
        assert_eq!(&dump[stack..stack + 64], &[0xab; 64]);
        assert_eq!(get32(thread, 44), 1232);
        let context = get32(thread, 48) as usize;
        assert_eq!(get64(&dump, context + 0xf8), 0x123456);
        assert_eq!(get64(&dump, context + 0x98), RSP);
        let memory_list = stream(&dump, 5);
        assert_eq!(get32(memory_list, 0), 1);
        assert_eq!(&memory_list[4..], &thread[28..44]);
    }

    #[test]
    fn exception_information_requires_readable_guest_pointees() {
        let (mut memory, cpu) = fixture();
        let info = 0x3000;
        let pointers = 0x3020;
        let record = 0x3040;
        let context = 0x3100;
        memory.write_u32(info, THREAD_ID).unwrap();
        memory.write_u64(info + 8, pointers).unwrap();
        memory.write_u64(pointers, record).unwrap();
        memory.write_u64(pointers + 8, context).unwrap();
        memory.write_u32(record, 0xe1234567).unwrap();
        memory.write_u64(record + 16, 0x123456).unwrap();
        memory.write_u32(record + 24, 1).unwrap();
        memory.write_u64(record + 32, 0xdeadbeef).unwrap();
        let mut injected = context_bytes(&cpu);
        put64(&mut injected, 0xf8, 0x987654);
        memory.write_bytes(context, &injected).unwrap();

        let dump = build(&memory, &cpu, THREAD_ID, 1, &[], info).unwrap();
        assert_eq!(get32(&dump, 8), 5);
        let exception = stream(&dump, 6);
        assert_eq!(exception.len(), 168);
        assert_eq!(get32(exception, 0), THREAD_ID);
        assert_eq!(get32(exception, 8), 0xe1234567);
        assert_eq!(get64(exception, 24), 0x123456);
        assert_eq!(get32(exception, 32), 1);
        assert_eq!(get64(exception, 40), 0xdeadbeef);
        assert_eq!(&exception[160..], &stream(&dump, 3)[44..]);
        let rva = get32(exception, 164) as usize;
        assert_eq!(get64(&dump, rva + 0xf8), 0x987654);

        memory.write_u32(record + 24, 16).unwrap();
        assert_eq!(
            build(&memory, &cpu, THREAD_ID, 1, &[], info),
            Err(ERROR_INVALID_PARAMETER)
        );
        memory.write_u32(record + 24, 0).unwrap();
        memory.write_u64(pointers + 8, u64::MAX).unwrap();
        assert_eq!(
            build(&memory, &cpu, THREAD_ID, 1, &[], info),
            Err(ERROR_NOACCESS)
        );
        memory.write_u32(info, THREAD_ID + 1).unwrap();
        assert_eq!(
            build(&memory, &cpu, THREAD_ID, 1, &[], info),
            Err(ERROR_INVALID_PARAMETER)
        );
    }

    #[test]
    fn refuses_stack_outside_tib_bounds() {
        let (mut memory, cpu) = fixture();
        memory.write_u64(TEB + 8, RSP).unwrap();
        assert_eq!(
            build(&memory, &cpu, THREAD_ID, 1, &[], 0),
            Err(ERROR_INVALID_PARAMETER)
        );
    }
}

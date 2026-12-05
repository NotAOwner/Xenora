// SPDX-License-Identifier: GPL-3.0-or-later

//! Boundary checks through the guest COM method trampolines.
use std::sync::Arc;
use xenora_loader::cpu::{CpuState, Register};
use xenora_loader::import_table::ImportName;
use xenora_loader::imports::{ImportRegistry, Win64Args};
use xenora_loader::memory::{GuestMemory, MemoryPermissions};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};

const DATA: u64 = 0x50000;
const STACK: u64 = 0x80800;

struct Guest {
    state: Arc<ServicesState>,
    registry: ImportRegistry,
    memory: GuestMemory,
    cpu: CpuState,
}

impl Guest {
    fn new() -> Self {
        let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
        let mut registry = ImportRegistry::new();
        register_standard_services(&mut registry, Arc::clone(&state));
        let mut memory = GuestMemory::new();
        memory
            .map_region(DATA, 0x1000, MemoryPermissions::READ_WRITE)
            .unwrap();
        memory
            .map_region(0x80000, 0x1000, MemoryPermissions::READ_WRITE)
            .unwrap();
        let cpu = CpuState::new(0, STACK);
        Self {
            state,
            registry,
            memory,
            cpu,
        }
    }

    fn args(&mut self, values: &[u64]) -> Win64Args {
        for (index, register) in [Register::Rcx, Register::Rdx, Register::R8, Register::R9]
            .into_iter()
            .enumerate()
        {
            self.cpu
                .set(register, values.get(index).copied().unwrap_or(0));
        }
        self.cpu.set(Register::Rsp, STACK);
        self.memory.write_u64(STACK, 0x1234).unwrap();
        for (index, value) in values.iter().enumerate().skip(4) {
            self.memory
                .write_u64(STACK + 40 + (index as u64 - 4) * 8, *value)
                .unwrap();
        }
        Win64Args::new(&self.cpu)
    }

    fn export(&mut self, symbol: &str, values: &[u64]) -> u32 {
        let args = self.args(values);
        let descriptor = self
            .registry
            .resolve("ole32.dll", &ImportName::Name(symbol.to_owned()))
            .unwrap();
        (descriptor.handler)(&args, &mut self.cpu, &mut self.memory).unwrap() as u32
    }

    fn method(&mut self, object: u64, slot: u64, values: &[u64]) -> u32 {
        let mut arguments = vec![object];
        arguments.extend_from_slice(values);
        self.args(&arguments);
        let vtable = self.memory.read_u64(object).unwrap();
        let address = self.memory.read_u64(vtable + slot * 8).unwrap();
        self.registry
            .dispatch(address, &mut self.cpu, &mut self.memory)
            .unwrap();
        assert_eq!(self.cpu.rip, 0x1234);
        self.cpu.get(Register::Rax) as u32
    }

    fn object(&self) -> u64 {
        self.memory.read_u64(DATA).unwrap()
    }

    fn stream(&mut self, tag: u16, bits: u16, channels: u16) -> (u64, u64) {
        // Windows GUID layout stores the first three fields little endian.
        self.memory
            .write_bytes(
                DATA + 16,
                &[
                    0x95, 3, 0xde, 0xbc, 0x2f, 0xe5, 0x7c, 0x46, 0x8e, 0x3d, 0xc4, 0x57, 0x92,
                    0x91, 0x69, 0x2e,
                ],
            )
            .unwrap();
        self.memory
            .write_bytes(
                DATA + 32,
                &[
                    0xd2, 0x64, 0x56, 0xa9, 0x14, 0x96, 0x35, 0x4f, 0xa7, 0x46, 0xde, 0x8d, 0xb6,
                    0x36, 0x17, 0xe6,
                ],
            )
            .unwrap();
        assert_eq!(self.export("CoInitializeEx", &[0, 0]), 0);
        assert_eq!(
            self.export("CoCreateInstance", &[DATA + 16, 0, 1, DATA + 32, DATA]),
            0
        );
        let enumerator = self.object();
        assert_eq!(self.method(enumerator, 4, &[0, 0, DATA]), 0);
        let device = self.object();
        self.memory
            .write_bytes(
                DATA + 48,
                &[
                    0x4c, 0xad, 0xb9, 0x1c, 0xfa, 0xdb, 0x32, 0x4c, 0xb1, 0x78, 0xc2, 0xf5, 0x68,
                    0xa7, 3, 0xb2,
                ],
            )
            .unwrap();
        assert_eq!(self.method(device, 3, &[DATA + 48, 1, 0, DATA]), 0);
        let client = self.object();
        assert_eq!(self.method(client, 4, &[DATA]), 0x88890001);
        // QueryInterface returns the same client identity and increments the count.
        assert_eq!(self.method(client, 0, &[DATA + 48, DATA]), 0);
        assert_eq!(self.object(), client);
        assert_eq!(self.method(client, 2, &[]), 1);
        let align = channels * bits / 8;
        let mut format = Vec::new();
        format.extend(tag.to_le_bytes());
        format.extend(channels.to_le_bytes());
        format.extend(48000u32.to_le_bytes());
        format.extend((48000u32 * u32::from(align)).to_le_bytes());
        format.extend(align.to_le_bytes());
        format.extend(bits.to_le_bytes());
        format.extend(0u16.to_le_bytes());
        self.memory.write_bytes(DATA + 80, &format).unwrap();
        self.memory.write_u32(DATA + 84, 44100).unwrap();
        assert_eq!(
            self.method(client, 3, &[0, 0, 0, 0, DATA + 80, 0]),
            0x88890008
        );
        self.memory.write_bytes(DATA + 80, &format).unwrap();
        assert_eq!(self.method(client, 7, &[0, DATA + 80, DATA]), 0);
        assert_eq!(self.object(), 0);
        assert_eq!(self.method(client, 3, &[0, 0, 0, 0, DATA + 80, 0]), 0);
        assert_eq!(
            self.method(client, 3, &[0, 0, 0, 0, DATA + 80, 0]),
            0x88890002
        );
        self.memory
            .write_bytes(
                DATA + 64,
                &[
                    0xfc, 0xac, 0x94, 0xf2, 0x46, 0x31, 0x83, 0x44, 0xa7, 0xbf, 0xad, 0xdc, 0xa7,
                    0xc2, 0x60, 0xe2,
                ],
            )
            .unwrap();
        assert_eq!(self.method(client, 14, &[DATA + 64, DATA]), 0);
        let render = self.object();
        assert_eq!(self.method(device, 2, &[]), 0);
        assert_eq!(self.method(enumerator, 2, &[]), 0);
        (client, render)
    }
}

#[test]
fn pcm16_mono_packet_errors_and_explicit_silence() {
    let mut guest = Guest::new();
    let (client, render) = guest.stream(1, 16, 1);
    guest.memory.write_u64(DATA, 0x1234).unwrap();
    assert_eq!(guest.method(render, 3, &[0, DATA]), 0);
    assert_eq!(guest.object(), 0x1234);
    assert_eq!(guest.method(render, 4, &[0, 0]), 0);
    assert_eq!(guest.method(render, 4, &[0, 0]), 0x88890007);
    assert_eq!(guest.method(render, 3, &[481, DATA]), 0x88890006);
    assert_eq!(guest.method(render, 3, &[2, DATA]), 0);
    let packet = guest.object();
    guest
        .memory
        .write_bytes(packet, &[0, 0x40, 0, 0x80])
        .unwrap();
    assert_eq!(guest.method(render, 3, &[1, DATA]), 0x88890007);
    assert_eq!(guest.method(render, 4, &[3, 0]), 0x88890009);
    assert_eq!(guest.method(render, 4, &[1, 0]), 0x88890009);
    guest.cpu.gs_base = 0x1000;
    assert_eq!(guest.method(render, 4, &[2, 0]), 0x88890007);
    guest.cpu.gs_base = 0;
    assert_eq!(guest.method(render, 4, &[2, 0]), 0);
    assert_eq!(guest.method(render, 4, &[2, 0]), 0x88890007);
    assert_eq!(guest.method(render, 3, &[1, DATA]), 0);
    assert_eq!(guest.method(render, 4, &[1, 2]), 0);
    assert_eq!(guest.state.drain_wasapi_pcm(4), vec![0.0; 8]);
    assert_eq!(guest.method(client, 6, &[DATA]), 0);
    assert_eq!(guest.memory.read_u32(DATA).unwrap(), 3);
    assert_eq!(guest.method(client, 10, &[]), 0);
    assert_eq!(
        guest.state.drain_wasapi_pcm(4),
        vec![0.5, 0.5, -1.0, -1.0, 0.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(guest.method(client, 6, &[DATA]), 0);
    assert_eq!(guest.memory.read_u32(DATA).unwrap(), 0);
    assert_eq!(guest.method(client, 2, &[]), 1);
    assert_eq!(guest.method(render, 2, &[]), 0);
    assert!(!guest.state.has_started_wasapi());
}

#[test]
fn float_stereo_packet_preserves_channel_order_and_stop_reset() {
    let mut guest = Guest::new();
    let (client, render) = guest.stream(3, 32, 2);
    assert_eq!(guest.method(render, 3, &[1, DATA]), 0);
    let packet = guest.object();
    guest.memory.write_u32(packet, f32::NAN.to_bits()).unwrap();
    assert_eq!(guest.method(render, 4, &[1, 0]), 0x80070057);
    guest.memory.write_u32(packet, 0.25f32.to_bits()).unwrap();
    guest
        .memory
        .write_u32(packet + 4, (-0.125f32).to_bits())
        .unwrap();
    assert_eq!(guest.method(render, 4, &[1, 0]), 0);
    assert_eq!(guest.method(client, 10, &[]), 0);
    assert_eq!(guest.method(client, 12, &[]), 0x88890005);
    assert_eq!(guest.state.drain_wasapi_pcm(1), vec![0.25, -0.125]);
    assert_eq!(guest.method(client, 11, &[]), 0);
    assert_eq!(guest.method(client, 12, &[]), 0);
    assert_eq!(guest.method(render, 2, &[]), 0);
    assert_eq!(guest.method(client, 2, &[]), 0);
}

const CAPTURE_IID: [u8; 16] = [
    0x64, 0xbd, 0xad, 0xc8, 0x1e, 0xe7, 0xa0, 0x48, 0xa4, 0xde, 0x18, 0x5c, 0x39, 0x5c, 0xd3, 0x17,
];
const CLOCK_IID: [u8; 16] = [
    0x4f, 0x31, 0x63, 0xcd, 0xba, 0x3f, 0x1b, 0x4a, 0x81, 0x2c, 0xef, 0x96, 0x35, 0x87, 0x28, 0xe7,
];
const LOOPBACK: u64 = 0x2_0000;
const EVENTCALLBACK: u64 = 0x4_0000;

impl Guest {
    fn kernel(&mut self, symbol: &str, values: &[u64]) -> u64 {
        let args = self.args(values);
        let descriptor = self
            .registry
            .resolve("kernel32.dll", &ImportName::Name(symbol.to_owned()))
            .unwrap();
        (descriptor.handler)(&args, &mut self.cpu, &mut self.memory).unwrap()
    }

    /// Another client on the default endpoint of one data flow, initialized
    /// with 48 kHz audio. A render client must have been created first.
    fn endpoint(&mut self, flow: u64, flags: u64, tag: u16, bits: u16, channels: u16) -> u64 {
        assert_eq!(
            self.export("CoCreateInstance", &[DATA + 16, 0, 1, DATA + 32, DATA]),
            0
        );
        let enumerator = self.object();
        assert_eq!(self.method(enumerator, 4, &[flow, 0, DATA]), 0);
        let device = self.object();
        assert_eq!(self.method(device, 3, &[DATA + 48, 1, 0, DATA]), 0);
        let client = self.object();
        let align = channels * bits / 8;
        let mut format = Vec::new();
        format.extend(tag.to_le_bytes());
        format.extend(channels.to_le_bytes());
        format.extend(48000u32.to_le_bytes());
        format.extend((48000u32 * u32::from(align)).to_le_bytes());
        format.extend(align.to_le_bytes());
        format.extend(bits.to_le_bytes());
        format.extend(0u16.to_le_bytes());
        self.memory.write_bytes(DATA + 112, &format).unwrap();
        // One hundred milliseconds of buffer.
        assert_eq!(
            self.method(client, 3, &[0, flags, 1_000_000, 0, DATA + 112, 0]),
            0
        );
        self.method(device, 2, &[]);
        self.method(enumerator, 2, &[]);
        client
    }

    fn service(&mut self, client: u64, iid: [u8; 16]) -> u64 {
        self.memory.write_bytes(DATA + 144, &iid).unwrap();
        assert_eq!(self.method(client, 14, &[DATA + 144, DATA]), 0);
        self.object()
    }

    /// GetBuffer, returning the HRESULT, the bytes of the packet, its flags
    /// and its device position. A successful packet is released in full.
    fn read(&mut self, capture: u64, bytes_per_frame: usize) -> (u32, Vec<u8>, u32, u64) {
        let result = self.method(capture, 3, &[DATA, DATA + 8, DATA + 12, DATA + 160, 0]);
        let frames = self.memory.read_u32(DATA + 8).unwrap() as usize;
        let flags = self.memory.read_u32(DATA + 12).unwrap();
        if result != 0 {
            return (result, Vec::new(), flags, 0);
        }
        let mut bytes = vec![0; frames * bytes_per_frame];
        self.memory.read_bytes(self.object(), &mut bytes).unwrap();
        let position = self.memory.read_u64(DATA + 160).unwrap();
        assert_eq!(self.method(capture, 4, &[frames as u64]), 0);
        (result, bytes, flags, position)
    }
}

#[test]
fn synthetic_capture_is_silent_until_loaded_and_encodes_the_client_format() {
    let mut guest = Guest::new();
    guest.stream(3, 32, 2);
    let float = guest.endpoint(1, 0, 3, 32, 2);
    let pcm16 = guest.endpoint(1, 0, 1, 16, 1);
    let float_capture = guest.service(float, CAPTURE_IID);
    let pcm16_capture = guest.service(pcm16, CAPTURE_IID);
    assert_eq!(guest.method(float, 10, &[]), 0);
    assert_eq!(guest.method(pcm16, 10, &[]), 0);

    // Empty by default: nothing is read from a host device.
    guest.state.run_wasapi_period(2);
    let (result, bytes, flags, position) = guest.read(float_capture, 8);
    assert_eq!((result, flags, position), (0, 2, 0));
    assert_eq!(bytes, [0; 16]);
    let (_, bytes, flags, _) = guest.read(pcm16_capture, 2);
    assert_eq!((bytes, flags), (vec![0; 4], 2));

    assert!(guest.state.set_wasapi_capture_signal(&[0.5]).is_err());
    assert!(
        guest
            .state
            .set_wasapi_capture_signal(&[f32::NAN, 0.0])
            .is_err()
    );
    // Left and right differ, and the second frame saturates PCM16.
    guest
        .state
        .set_wasapi_capture_signal(&[0.5, -0.25, 2.0, 2.0, -2.0, -2.0])
        .unwrap();
    guest.state.run_wasapi_period(2);
    let (_, bytes, flags, position) = guest.read(float_capture, 8);
    assert_eq!((flags, position), (0, 2));
    let samples: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|sample| f32::from_le_bytes(*sample))
        .collect();
    assert_eq!(samples, [0.5, -0.25, 2.0, 2.0]);
    let (_, bytes, _, _) = guest.read(pcm16_capture, 2);
    assert_eq!(bytes, [0x00, 0x10, 0xff, 0x7f]);

    // The rest of the signal, padded with silence.
    guest.state.run_wasapi_period(3);
    let (_, bytes, flags, position) = guest.read(pcm16_capture, 2);
    assert_eq!((flags, position), (0, 4));
    assert_eq!(bytes, [0x00, 0x80, 0, 0, 0, 0]);
    let (_, _, flags, _) = guest.read(float_capture, 8);
    assert_eq!(flags, 0);
    guest.state.run_wasapi_period(1);
    assert_eq!(guest.read(float_capture, 8).2, 2);
    assert_eq!(guest.read(float_capture, 8).0, 0x0889_0001);
}

#[test]
fn loopback_records_the_clipped_mix_and_events_follow_ready_buffers() {
    let mut guest = Guest::new();
    let (client, render) = guest.stream(3, 32, 2);
    let loopback = guest.endpoint(0, LOOPBACK | EVENTCALLBACK, 1, 16, 2);
    let replaced = guest.kernel("CreateEventW", &[0, 0, 0, 0]);
    let event = guest.kernel("CreateEventW", &[0, 0, 0, 0]);
    assert!(replaced != 0 && event != 0);
    // A later SetEventHandle replaces the earlier event.
    assert_eq!(guest.method(loopback, 13, &[replaced]), 0);
    assert_eq!(guest.method(loopback, 13, &[event]), 0);
    let capture = guest.service(loopback, CAPTURE_IID);

    assert_eq!(guest.method(render, 3, &[2, DATA]), 0);
    let packet = guest.object();
    for (index, sample) in [0.25f32, -0.5, 1.5, -1.5].into_iter().enumerate() {
        guest
            .memory
            .write_u32(packet + index as u64 * 4, sample.to_bits())
            .unwrap();
    }
    assert_eq!(guest.method(render, 4, &[2, 0]), 0);
    // A stopped stream records nothing and its event stays clear.
    guest.state.run_wasapi_period(2);
    assert_eq!(guest.kernel("WaitForSingleObject", &[event, 0]), 258);
    assert_eq!(guest.method(loopback, 10, &[]), 0);
    assert_eq!(guest.method(client, 10, &[]), 0);
    assert_eq!(guest.state.run_wasapi_period(2), [0.25, -0.5, 1.0, -1.0]);
    assert_eq!(guest.kernel("WaitForSingleObject", &[event, 0]), 0);
    assert_eq!(guest.kernel("WaitForSingleObject", &[replaced, 0]), 258);
    assert_eq!(guest.method(loopback, 6, &[DATA]), 0);
    assert_eq!(guest.memory.read_u32(DATA).unwrap(), 2);
    let (_, bytes, flags, position) = guest.read(capture, 4);
    assert_eq!((flags, position), (0, 0));
    assert_eq!(bytes, [0x00, 0x20, 0x00, 0xc0, 0xff, 0x7f, 0x00, 0x80]);
}

#[test]
fn clock_and_flag_boundaries_before_and_after_initialization() {
    let mut guest = Guest::new();
    let (client, _) = guest.stream(3, 32, 2);
    // The clock interface of an uninitialized client exists but cannot read.
    assert_eq!(
        guest.export("CoCreateInstance", &[DATA + 16, 0, 1, DATA + 32, DATA]),
        0
    );
    let enumerator = guest.object();
    assert_eq!(guest.method(enumerator, 4, &[0, 0, DATA]), 0);
    let device = guest.object();
    assert_eq!(guest.method(device, 3, &[DATA + 48, 1, 0, DATA]), 0);
    let fresh = guest.object();
    guest.memory.write_bytes(DATA + 144, &CLOCK_IID).unwrap();
    assert_eq!(guest.method(fresh, 14, &[DATA + 144, DATA]), 0x8889_0001);
    assert_eq!(guest.method(fresh, 13, &[0]), 0x8889_0001);
    assert_eq!(guest.method(fresh, 0, &[DATA + 144, DATA]), 0);
    let clock = guest.object();
    for slot in [3, 4, 5] {
        assert_eq!(guest.method(clock, slot, &[DATA, 0]), 0x8889_0001);
    }
    assert_eq!(guest.method(clock, 2, &[]), 0);
    // Other stream flags and exclusive mode remain unimplemented.
    for (share, flags) in [(0, 0x8_0000), (0, EVENTCALLBACK | 0x8000_0000), (1, 0)] {
        assert_eq!(
            guest.method(fresh, 3, &[share, flags, 0, 0, DATA + 80, 0]),
            0x8000_4001
        );
    }
    assert_eq!(guest.method(fresh, 2, &[]), 0);
    assert_eq!(guest.method(client, 13, &[0]), 0x8889_0011);
    // A PCM16 clock counts the bytes of its own frame size.
    let mono = guest.endpoint(0, 0, 1, 16, 1);
    let clock = guest.service(mono, CLOCK_IID);
    assert_eq!(guest.method(clock, 3, &[DATA]), 0);
    assert_eq!(guest.memory.read_u64(DATA).unwrap(), 96_000);
}

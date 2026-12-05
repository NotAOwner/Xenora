// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded Media Foundation source reader over `xenora-media`, plus the
//! mfplat object model it depends on: IMFMediaBuffer, IMFSample,
//! IMFMediaType and IMFByteStream as guest COM objects.
//!
//! Public layouts come exclusively from the Microsoft Learn documentation of
//! mfobjects.idl, mfidl.idl, mfreadwrite.idl and mfapi.h. Video decodes to
//! 32-bit BGRA frames and AAC/PCM audio to interleaved signed 16-bit PCM
//! through the clean-room `xenora-media` native boundary. Media bytes never
//! leave the synthetic guest VFS contract: URL resolution is clamped to the
//! virtual drives, and the bounded host decode pipeline reads a scratch copy
//! that is deleted when the reader is released. No protected content, network
//! input, Xbox title media or commercial codec is admitted.

use super::ServicesState;
use crate::cpu::ExitReason;
use crate::imports::{ImportRegistry, ServiceStatus};
use crate::memory::{GuestMemory, MemoryError, PROCESS_HEAP};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use xenora_media::native::NativeAvDecoder;

pub(crate) const MOD: &str = "xenora_mfreadwrite.dll";
pub(crate) const MFPLAT: &str = "mfplat.dll";
pub(crate) const MFREADWRITE: &str = "mfreadwrite.dll";
pub(crate) const E_POINTER: u64 = 0x8000_4003;
pub(crate) const E_NOINTERFACE: u64 = 0x8000_4002;
pub(crate) const E_NOTIMPL: u64 = 0x8000_4001;
pub(crate) const E_INVALIDARG: u64 = 0x8007_0057;
pub(crate) const E_OUTOFMEMORY: u64 = 0x8007_000e;
pub(crate) const MF_E_INVALIDMEDIATYPE: u64 = 0xc00d_36b4;
pub(crate) const MF_E_INVALIDSTREAMNUMBER: u64 = 0xc00d_36b3;
pub(crate) const MF_E_INVALIDREQUEST: u64 = 0xc00d_36b2;
pub(crate) const MF_E_NOT_FOUND: u64 = 0xc00d_36e6;
pub(crate) const MF_E_INVALIDTYPE: u64 = 0xc00d_36bd;
pub(crate) const ERROR_FILE_NOT_FOUND: u64 = 0x8007_0002;
pub(crate) const ERROR_PATH_NOT_FOUND: u64 = 0x8007_0003;
pub(crate) const E_ACCESSDENIED: u64 = 0x8007_0005;
pub(crate) const LIMIT: ExitReason = ExitReason::IllegalInstruction(0xfe);
pub(crate) const UNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
/// IID_IMFAttributes 2cd2d921-c447-44a7-a13c-4adabfc247e3
pub(crate) const IID_ATTRIBUTES: [u8; 16] = [
    0x21, 0xd9, 0xd2, 0x2c, 0x47, 0xc4, 0xa7, 0x44, 0xa1, 0x3c, 0x4a, 0xda, 0xbf, 0xc2, 0x47, 0xe3,
];
/// IID_IMFMediaType 44ae0fa8-ea31-4109-8d2e-4cae4997c555
pub(crate) const IID_MEDIA_TYPE: [u8; 16] = [
    0xa8, 0x0f, 0xae, 0x44, 0x31, 0xea, 0x09, 0x41, 0x8d, 0x2e, 0x4c, 0xae, 0x49, 0x97, 0xc5, 0x55,
];
/// IID_IMFMediaBuffer 045fa593-8799-42b8-bc8d-8968c6453507
pub(crate) const IID_MEDIA_BUFFER: [u8; 16] = [
    0x93, 0xa5, 0x5f, 0x04, 0x99, 0x87, 0xb8, 0x42, 0xbc, 0x8d, 0x89, 0x68, 0xc6, 0x45, 0x35, 0x07,
];
/// IID_IMFSample c40a00f2-b93a-4d80-ae8c-5a1c634f58e4
pub(crate) const IID_SAMPLE: [u8; 16] = [
    0xf2, 0x00, 0x0a, 0xc4, 0x3a, 0xb9, 0x80, 0x4d, 0xae, 0x8c, 0x5a, 0x1c, 0x63, 0x4f, 0x58, 0xe4,
];
/// IID_IMFByteStream ad4c1b00-4bf7-422f-9175-756693d9130d
pub(crate) const IID_BYTE_STREAM: [u8; 16] = [
    0x00, 0x1b, 0x4c, 0xad, 0xf7, 0x4b, 0x2f, 0x42, 0x91, 0x75, 0x75, 0x66, 0x93, 0xd9, 0x13, 0x0d,
];
/// IID_IMFSourceReader 70ae66f2-c809-4e4f-8915-bdcb406b7993
pub(crate) const IID_SOURCE_READER: [u8; 16] = [
    0xf2, 0x66, 0xae, 0x70, 0x09, 0xc8, 0x4f, 0x4e, 0x89, 0x15, 0xbd, 0xcb, 0x40, 0x6b, 0x79, 0x93,
];
/// MF_MT_MAJOR_TYPE 48eba18e-f8c9-4687-bf11-0a74c9f96a8f
pub(crate) const MT_MAJOR: [u8; 16] = [
    0x8e, 0xa1, 0xeb, 0x48, 0xc9, 0xf8, 0x87, 0x46, 0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f,
];
/// MF_MT_SUBTYPE f7e34c9a-42e8-4714-b74b-cb29d72c35e5
pub(crate) const MT_SUBTYPE: [u8; 16] = [
    0x9a, 0x4c, 0xe3, 0xf7, 0xe8, 0x42, 0x14, 0x47, 0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5,
];
/// MFMediaType_Audio 73647561-0000-0010-8000-00aa00389b71
pub(crate) const MEDIA_AUDIO: [u8; 16] = [
    0x61, 0x75, 0x64, 0x73, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MFMediaType_Video 73646976-0000-0010-8000-00aa00389b71
pub(crate) const MEDIA_VIDEO: [u8; 16] = [
    0x76, 0x69, 0x64, 0x73, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MFAudioFormat_PCM 00000001-0000-0010-8000-00aa00389b71
pub(crate) const AUDIO_PCM: [u8; 16] = [
    1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MFAudioFormat_Float 00000003-0000-0010-8000-00aa00389b71
pub(crate) const AUDIO_FLOAT: [u8; 16] = [
    3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MFAudioFormat_AAC 00001610-0000-0010-8000-00aa00389b71
pub(crate) const AUDIO_AAC: [u8; 16] = [
    0x10, 0x16, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MFVideoFormat_RGB32 00000016-0000-0010-8000-00aa00389b71
pub(crate) const VIDEO_RGB32: [u8; 16] = [
    0x16, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MFVideoFormat_ARGB32 00000015-0000-0010-8000-00aa00389b71
pub(crate) const VIDEO_ARGB32: [u8; 16] = [
    0x15, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MFVideoFormat_H264 34363248-0000-0010-8000-00aa00389b71
pub(crate) const VIDEO_H264: [u8; 16] = [
    0x48, 0x32, 0x36, 0x34, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
/// MF_MT_FRAME_SIZE 1652c33d-4958-4989-9991-291c75b2a1c5 — documented public key
pub(crate) const MT_FRAME_SIZE: [u8; 16] = [
    0x3d, 0xc3, 0x52, 0x16, 0x58, 0x49, 0x89, 0x49, 0x99, 0x91, 0x29, 0x1c, 0x75, 0xb2, 0xa1, 0xc5,
];
/// MF_MT_FRAME_RATE c459a2e2-102c-42a8-b74b-89d2b4a25d22 — documented public key
pub(crate) const MT_FRAME_RATE: [u8; 16] = [
    0xe2, 0xa2, 0x59, 0xc4, 0x2c, 0x10, 0xa8, 0x42, 0xb7, 0x4b, 0x89, 0xd2, 0xb4, 0xa2, 0x5d, 0x22,
];
/// MF_MT_AUDIO_SAMPLES_PER_SECOND 5faeeae7-0290-4c31-9e8a-c534f68d9dba
pub(crate) const MT_RATE: [u8; 16] = [
    0xe7, 0xea, 0xae, 0x5f, 0x90, 0x02, 0x31, 0x4c, 0x9e, 0x8a, 0xc5, 0x34, 0xf6, 0x8d, 0x9d, 0xba,
];
/// MF_MT_AUDIO_NUM_CHANNELS 37e48bf5-645e-4c5b-89de-ada9e29b696a
pub(crate) const MT_CHANNELS: [u8; 16] = [
    0xf5, 0x8b, 0xe4, 0x37, 0x5e, 0x64, 0x5b, 0x4c, 0x89, 0xde, 0xad, 0xa9, 0xe2, 0x9b, 0x69, 0x6a,
];
/// MF_MT_AUDIO_BITS_PER_SAMPLE f2deb57f-40fa-4764-aa33-ed4f2d1ff669
pub(crate) const MT_BITS: [u8; 16] = [
    0x7f, 0xb5, 0xde, 0xf2, 0xfa, 0x40, 0x64, 0x47, 0xaa, 0x33, 0xed, 0x4f, 0x2d, 0x1f, 0xf6, 0x69,
];
/// MF_MT_AUDIO_BLOCK_ALIGNMENT 322de230-9eeb-43bd-ab7a-ff412251541d
pub(crate) const MT_ALIGN: [u8; 16] = [
    0x30, 0xe2, 0x2d, 0x32, 0xeb, 0x9e, 0xbd, 0x43, 0xab, 0x7a, 0xff, 0x41, 0x22, 0x51, 0x54, 0x1d,
];
/// MF_MT_AUDIO_AVG_BYTES_PER_SECOND 1aab75c8-cfef-451c-ab95-ac034b8e1731
pub(crate) const MT_AVG: [u8; 16] = [
    0xc8, 0x75, 0xab, 0x1a, 0xef, 0xcf, 0x1c, 0x45, 0xab, 0x95, 0xac, 0x03, 0x4b, 0x8e, 0x17, 0x31,
];
/// MF_MT_ALL_SAMPLES_INDEPENDENT c9173739-5e56-461c-b713-46fb995cb95f
pub(crate) const MT_INDEPENDENT: [u8; 16] = [
    0x39, 0x37, 0x17, 0xc9, 0x56, 0x5e, 0x1c, 0x46, 0xb7, 0x13, 0x46, 0xfb, 0x99, 0x5c, 0xb9, 0x5f,
];
/// MF_PD_DURATION 6c990d33-9738-4c74-a60a-5b16d482a44c is the documented
/// presentation duration key; Xenora uses the public blob layout.
pub(crate) const PD_DURATION: [u8; 16] = [
    0x33, 0x0d, 0x99, 0x6c, 0x38, 0x97, 0x74, 0x4c, 0xa6, 0x0a, 0x5b, 0x16, 0xd4, 0x82, 0xa4, 0x4c,
];
/// MF_SOURCE_READER_MEDIASOURCE 879a5c6f-7d5a-4e39-8e9c-3b3e4b6d5a3c is not
/// public; the documented GetPresentationAttribute contract indexes the media
/// source by REFIID. The public IMFMediaSource IID is used per mfidl.idl.
pub(crate) const IID_MEDIA_SOURCE: [u8; 16] = [
    0x8d, 0x80, 0x9a, 0x27, 0xc7, 0xae, 0xc8, 0x40, 0x9c, 0x6b, 0xa6, 0xb4, 0x92, 0xc7, 0x8a, 0x66,
];

pub(crate) const STREAM_VIDEO: u32 = 0;
pub(crate) const STREAM_AUDIO: u32 = 1;
pub(crate) const READER_FIRST_VIDEO: u32 = 0xffff_fffc;
pub(crate) const READER_FIRST_AUDIO: u32 = 0xffff_fffd;
pub(crate) const READER_ANY: u32 = 0xffff_fffe;
pub(crate) const READERF_ENDOFSTREAM: u32 = 1;
// The bounded synchronous decode model never produces NEWSTREAM,
// NATIVEMEDIATYPECHANGED, CURRENTMEDIATYPECHANGED or STREAMTICK: the stream
// set is fixed at open, the output formats never change mid-stream, and no
// source-driven stream ticks exist in a fully local seekable file.

pub(crate) fn fault(e: MemoryError) -> ExitReason {
    ExitReason::MemoryFault(e)
}

pub(crate) fn read_guid(m: &GuestMemory, ptr: u64) -> Result<[u8; 16], ExitReason> {
    let mut g = [0; 16];
    m.read_bytes(ptr, &mut g).map_err(fault)?;
    Ok(g)
}

/// Attribute value in a media type store.
#[derive(Clone)]
pub(crate) enum AttrValue {
    U32(u32),
    U64(u64),
    Guid([u8; 16]),
}

pub(crate) struct MediaTypeStore {
    pub items: BTreeMap<[u8; 16], AttrValue>,
}

/// One decoded video frame or audio chunk staged for ReadSample.
/// The AVFoundation decoder objects are conservatively non-Send in objc2.
/// Every access happens exclusively under the `MfState` mutex, so no two
/// threads can ever touch the decoder concurrently; this wrapper only
/// asserts that serialized discipline to the type system.
pub(crate) struct DecoderCell(pub NativeAvDecoder);
unsafe impl Send for DecoderCell {}

pub(crate) struct ReaderCore {
    pub decoder: DecoderCell,
    /// Scratch file backing the decoder, deleted when the reader drops.
    pub scratch: std::path::PathBuf,
    pub video_selected: bool,
    pub audio_selected: bool,
    pub video_done: bool,
    pub audio_done: bool,
}

pub(crate) enum ObjectKind {
    Buffer {
        data: u64,
        max: u32,
        len: u32,
        locks: u32,
    },
    Sample {
        buffers: Vec<u64>,
        time: u64,
        duration: u64,
        flags: u32,
    },
    MediaType(MediaTypeStore),
    ByteStream {
        bytes: Vec<u8>,
        position: u64,
        closed: bool,
    },
    Reader(Box<ReaderCore>),
}

pub(crate) struct MfObject {
    pub refs: u32,
    pub kind: ObjectKind,
}

#[derive(Default)]
pub(crate) struct MfState {
    pub objects: BTreeMap<u64, MfObject>,
    /// vtable method addresses per object type, filled at registration.
    pub tables: ObjectTables,
}

#[derive(Default)]
pub(crate) struct ObjectTables {
    pub buffer: Vec<u64>,
    pub sample: Vec<u64>,
    pub media_type: Vec<u64>,
    pub byte_stream: Vec<u64>,
    pub reader: Vec<u64>,
}

pub(crate) type Shared = Arc<Mutex<MfState>>;

pub(crate) fn alloc_object(m: &mut GuestMemory, methods: &[u64]) -> Result<u64, ExitReason> {
    let p = m
        .map_heap_allocation(PROCESS_HEAP, 8 + methods.len() * 8)
        .map_err(fault)?;
    let mut bytes = Vec::with_capacity(8 + methods.len() * 8);
    bytes.extend((p + 8).to_le_bytes());
    for method in methods {
        bytes.extend(method.to_le_bytes());
    }
    if let Err(e) = m.write_bytes(p, &bytes) {
        m.release_heap_allocation(PROCESS_HEAP, p);
        return Err(fault(e));
    }
    Ok(p)
}

pub(crate) fn insert_object(
    s: &mut MfState,
    m: &mut GuestMemory,
    table: &[u64],
    kind: ObjectKind,
) -> Result<u64, ExitReason> {
    if s.objects.len() >= 256 {
        return Err(LIMIT);
    }
    let p = alloc_object(m, table)?;
    s.objects.insert(p, MfObject { refs: 1, kind });
    Ok(p)
}

pub(crate) fn add_ref(s: &mut MfState, p: u64) -> Result<u64, ExitReason> {
    let o = s.objects.get_mut(&p).ok_or(LIMIT)?;
    o.refs = o.refs.checked_add(1).ok_or(LIMIT)?;
    Ok(u64::from(o.refs))
}

fn drop_payload(s: &mut MfState, m: &mut GuestMemory, kind: ObjectKind) -> Result<(), ExitReason> {
    match kind {
        ObjectKind::Sample { buffers, .. } => {
            for buffer in buffers {
                release(s, m, buffer)?;
            }
        }
        ObjectKind::Buffer { data, .. } => {
            if !m.release_heap_allocation(PROCESS_HEAP, data) {
                return Err(LIMIT);
            }
        }
        ObjectKind::Reader(core) => {
            let _ = std::fs::remove_file(&core.scratch);
        }
        ObjectKind::MediaType(_) | ObjectKind::ByteStream { .. } => {}
    }
    Ok(())
}

pub(crate) fn release(s: &mut MfState, m: &mut GuestMemory, p: u64) -> Result<u64, ExitReason> {
    let o = s.objects.get_mut(&p).ok_or(LIMIT)?;
    o.refs = o.refs.checked_sub(1).ok_or(LIMIT)?;
    let left = o.refs;
    if left == 0 {
        let o = s.objects.remove(&p).ok_or(LIMIT)?;
        drop_payload(s, m, o.kind)?;
        if !m.release_heap_allocation(PROCESS_HEAP, p) {
            return Err(LIMIT);
        }
    }
    Ok(u64::from(left))
}

pub(crate) fn query_interface(
    s: &mut MfState,
    m: &mut GuestMemory,
    p: u64,
    id: u64,
    out: u64,
) -> Result<u64, ExitReason> {
    if out == 0 {
        return Ok(E_POINTER);
    }
    m.write_u64(out, 0).map_err(fault)?;
    let id = read_guid(m, id)?;
    let expected: &[&[u8; 16]] = match &s.objects.get(&p).ok_or(LIMIT)?.kind {
        ObjectKind::Buffer { .. } => &[&IID_MEDIA_BUFFER],
        ObjectKind::Sample { .. } => &[&IID_SAMPLE, &IID_ATTRIBUTES],
        ObjectKind::MediaType(_) => &[&IID_MEDIA_TYPE, &IID_ATTRIBUTES],
        ObjectKind::ByteStream { .. } => &[&IID_BYTE_STREAM],
        ObjectKind::Reader(_) => &[&IID_SOURCE_READER],
    };
    if id != UNKNOWN && !expected.iter().any(|iface| **iface == id) {
        return Ok(E_NOINTERFACE);
    }
    add_ref(s, p)?;
    m.write_u64(out, p).map_err(fault)?;
    Ok(0)
}

pub(crate) fn check(m: &GuestMemory, p: u64, n: usize) -> Result<(), ExitReason> {
    m.validate_access(p, n, "write").map_err(fault)
}

pub(crate) fn w32(m: &mut GuestMemory, p: u64, v: u32) -> Result<(), ExitReason> {
    if p != 0 {
        m.write_u32(p, v).map_err(fault)?;
    }
    Ok(())
}

pub(crate) fn w64(m: &mut GuestMemory, p: u64, v: u64) -> Result<(), ExitReason> {
    if p != 0 {
        m.write_u64(p, v).map_err(fault)?;
    }
    Ok(())
}

/// Reads one NUL-terminated UTF-16 guest string, strictly validated.
pub(crate) fn wide_string(m: &GuestMemory, p: u64) -> Result<Option<Vec<u16>>, ExitReason> {
    if p == 0 {
        return Ok(None);
    }
    let mut units = Vec::new();
    for i in 0..4096u64 {
        let at = p.checked_add(i * 2).ok_or(LIMIT)?;
        let mut b = [0; 2];
        if m.read_bytes(at, &mut b).is_err() {
            return Err(LIMIT);
        }
        let unit = u16::from_le_bytes(b);
        if unit == 0 {
            return Ok(Some(units));
        }
        units.push(unit);
    }
    Err(LIMIT)
}

/// IMFMediaBuffer methods, slots 3..=7 after the IUnknown triple.
fn buffer_method(
    s: &mut MfState,
    a: &crate::imports::Win64Args,
    m: &mut GuestMemory,
    slot: usize,
) -> Result<u64, ExitReason> {
    let ObjectKind::Buffer {
        data,
        max,
        len,
        locks,
    } = &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
    else {
        return Err(LIMIT);
    };
    match slot {
        3 => {
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            check(m, a.rdx, 8)?;
            if a.r8 != 0 {
                check(m, a.r8, 4)?;
            }
            if a.r9 != 0 {
                check(m, a.r9, 4)?;
            }
            let n = locks.checked_add(1).ok_or(LIMIT)?;
            w64(m, a.rdx, *data)?;
            w32(m, a.r8, *max)?;
            w32(m, a.r9, *len)?;
            *locks = n;
            Ok(0)
        }
        4 => {
            if *locks == 0 {
                return Ok(MF_E_INVALIDREQUEST);
            }
            *locks -= 1;
            Ok(0)
        }
        5 | 7 => {
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            w32(m, a.rdx, if slot == 5 { *len } else { *max })?;
            Ok(0)
        }
        6 => {
            if a.rdx as u32 > *max {
                return Ok(E_INVALIDARG);
            }
            *len = a.rdx as u32;
            Ok(0)
        }
        _ => Ok(E_NOTIMPL),
    }
}

/// IMFSample methods at slots 33..=46 after IUnknown + IMFAttributes.
fn sample_method(
    s: &mut MfState,
    a: &crate::imports::Win64Args,
    m: &mut GuestMemory,
    slot: usize,
) -> Result<u64, ExitReason> {
    // Read the sample fields; buffer list cloned for operations that nest.
    let (mut buffers, time, duration, flags) = match &s.objects.get(&a.rcx).ok_or(LIMIT)?.kind {
        ObjectKind::Sample {
            buffers,
            time,
            duration,
            flags,
        } => (buffers.clone(), *time, *duration, *flags),
        _ => return Err(LIMIT),
    };
    match slot {
        33 | 35 | 37 | 39 | 45 => {
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            match slot {
                33 => w32(m, a.rdx, flags)?,
                35 => w64(m, a.rdx, time)?,
                37 => w64(m, a.rdx, duration)?,
                39 => w32(m, a.rdx, buffers.len() as u32)?,
                _ => {
                    let mut total = 0u32;
                    for b in &buffers {
                        let ObjectKind::Buffer { len, .. } = &s.objects.get(b).ok_or(LIMIT)?.kind
                        else {
                            return Err(LIMIT);
                        };
                        total = total.checked_add(*len).ok_or(LIMIT)?;
                    }
                    w32(m, a.rdx, total)?;
                }
            }
            Ok(0)
        }
        34 | 36 | 38 => {
            if let ObjectKind::Sample {
                time,
                duration,
                flags,
                ..
            } = &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
            {
                match slot {
                    34 => *flags = a.rdx as u32,
                    36 => *time = a.rdx,
                    _ => *duration = a.rdx,
                }
            }
            Ok(0)
        }
        40 => {
            // GetBufferByIndex(index, out)
            let index = a.rdx as u32 as usize;
            let out = a.r8;
            if out == 0 {
                return Ok(E_POINTER);
            }
            check(m, out, 8)?;
            m.write_u64(out, 0).map_err(fault)?;
            let Some(&b) = buffers.get(index) else {
                return Ok(E_INVALIDARG);
            };
            add_ref(s, b)?;
            m.write_u64(out, b).map_err(fault)?;
            Ok(0)
        }
        41 => {
            // ConvertToContiguousBuffer(out): supported only for single-buffer samples.
            let out = a.rdx;
            if out == 0 {
                return Ok(E_POINTER);
            }
            check(m, out, 8)?;
            m.write_u64(out, 0).map_err(fault)?;
            if buffers.len() != 1 {
                return Ok(MF_E_INVALIDREQUEST);
            }
            let b = buffers[0];
            add_ref(s, b)?;
            m.write_u64(out, b).map_err(fault)?;
            Ok(0)
        }
        42 => {
            // AddBuffer(buffer)
            let b = a.rdx;
            if !matches!(
                s.objects.get(&b).map(|o| &o.kind),
                Some(ObjectKind::Buffer { .. })
            ) {
                return Ok(E_INVALIDARG);
            }
            if buffers.len() >= 16 {
                return Ok(E_OUTOFMEMORY);
            }
            add_ref(s, b)?;
            buffers.push(b);
            if let ObjectKind::Sample {
                buffers: target, ..
            } = &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
            {
                *target = buffers;
            }
            Ok(0)
        }
        43 => {
            // RemoveBufferByIndex(index)
            let index = a.rdx as u32 as usize;
            if index >= buffers.len() {
                return Ok(E_INVALIDARG);
            }
            let b = buffers.remove(index);
            if let ObjectKind::Sample {
                buffers: target, ..
            } = &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
            {
                *target = buffers;
            }
            release(s, m, b)?;
            Ok(0)
        }
        44 => {
            // RemoveAllBuffers
            if let ObjectKind::Sample {
                buffers: target, ..
            } = &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
            {
                std::mem::swap(target, &mut buffers);
            }
            for b in buffers {
                release(s, m, b)?;
            }
            Ok(0)
        }
        46 => {
            // CopyToBuffer(buffer): concatenated payload must fit the target.
            let b = a.rdx;
            let (dest_data, dest_max) = match &s.objects.get(&b).ok_or(LIMIT)?.kind {
                ObjectKind::Buffer { data, max, .. } => (*data, *max),
                _ => return Ok(E_INVALIDARG),
            };
            let mut offset = 0u64;
            for source in &buffers {
                let ObjectKind::Buffer { data, len, .. } =
                    &s.objects.get(source).ok_or(LIMIT)?.kind
                else {
                    return Err(LIMIT);
                };
                if offset + u64::from(*len) > u64::from(dest_max) {
                    return Ok(MF_E_INVALIDREQUEST);
                }
                let mut chunk = vec![0; *len as usize];
                m.read_bytes(*data, &mut chunk).map_err(fault)?;
                m.write_bytes(dest_data + offset, &chunk).map_err(fault)?;
                offset += u64::from(*len);
            }
            if let ObjectKind::Buffer { len, .. } = &mut s.objects.get_mut(&b).ok_or(LIMIT)?.kind {
                *len = offset as u32;
            }
            Ok(0)
        }
        _ => Ok(E_NOTIMPL),
    }
}

fn media_store_items(s: &mut MfState, p: u64) -> Option<&mut BTreeMap<[u8; 16], AttrValue>> {
    match &mut s.objects.get_mut(&p)?.kind {
        ObjectKind::MediaType(store) => Some(&mut store.items),
        _ => None,
    }
}

/// IMFMediaType attribute accessors: GetUINT32/GetUINT64/GetGUID plus
/// SetUINT32/SetUINT64/SetGUID, store counts and item enumeration. Slot
/// layout follows the public IMFAttributes order.
fn media_type_method(
    s: &mut MfState,
    a: &crate::imports::Win64Args,
    m: &mut GuestMemory,
    slot: usize,
) -> Result<u64, ExitReason> {
    match slot {
        4 => {
            // GetItemType(key, out): public MF_ATTRIBUTE_TYPE ordinals.
            if a.r8 == 0 {
                return Ok(E_POINTER);
            }
            let key = read_guid(m, a.rdx)?;
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            let Some(v) = items.get(&key) else {
                return Ok(MF_E_NOT_FOUND);
            };
            let kind = match v {
                AttrValue::U32(_) => 19,
                AttrValue::U64(_) => 20,
                AttrValue::Guid(_) => 72,
            };
            w32(m, a.r8, kind)?;
            Ok(0)
        }
        32 => {
            // CopyAllItems(destination): merge every key into the target store.
            let target = a.rdx;
            let source_items = media_store_items(s, a.rcx).ok_or(LIMIT)?.clone();
            if media_store_items(s, target).is_none() {
                return Ok(E_INVALIDARG);
            }
            let items = media_store_items(s, target).ok_or(LIMIT)?;
            for (key, value) in source_items {
                if !items.contains_key(&key) && items.len() >= 256 {
                    return Ok(E_OUTOFMEMORY);
                }
                items.insert(key, value);
            }
            Ok(0)
        }
        7 | 8 | 10 => {
            // getters: (key, out)
            if a.r8 == 0 {
                return Ok(E_POINTER);
            }
            let key = read_guid(m, a.rdx)?;
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            let Some(v) = items.get(&key) else {
                return Ok(MF_E_NOT_FOUND);
            };
            let ok = match (slot, v) {
                (7, AttrValue::U32(x)) => m.write_u32(a.r8, *x).map_err(fault).map(|_| true)?,
                (8, AttrValue::U64(x)) => m.write_u64(a.r8, *x).map_err(fault).map(|_| true)?,
                (10, AttrValue::Guid(x)) => m.write_bytes(a.r8, x).map_err(fault).map(|_| true)?,
                _ => false,
            };
            Ok(if ok { 0 } else { MF_E_INVALIDTYPE })
        }
        21 | 22 | 24 => {
            // setters: (key, value-or-ptr)
            let key = read_guid(m, a.rdx)?;
            let value = match slot {
                21 => AttrValue::U32(a.r8 as u32),
                22 => AttrValue::U64(a.r8),
                _ => AttrValue::Guid(read_guid(m, a.r8)?),
            };
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            if !items.contains_key(&key) && items.len() >= 256 {
                return Ok(E_OUTOFMEMORY);
            }
            items.insert(key, value);
            Ok(0)
        }
        30 => {
            // GetCount(out)
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            w32(m, a.rdx, items.len() as u32)?;
            Ok(0)
        }
        31 => {
            // GetItemByIndex(index, key-out, propvariant): only key-only form.
            if a.r8 == 0 {
                return Ok(E_POINTER);
            }
            if a.r9 != 0 {
                return Ok(E_NOTIMPL);
            }
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            let Some((key, _)) = items.iter().nth(a.rdx as u32 as usize) else {
                return Ok(E_INVALIDARG);
            };
            let key = *key;
            m.write_bytes(a.r8, &key).map_err(fault)?;
            Ok(0)
        }
        33 => {
            // GetMajorType(out)
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            let Some(AttrValue::Guid(major)) = items.get(&MT_MAJOR) else {
                return Ok(MF_E_NOT_FOUND);
            };
            let major = *major;
            m.write_bytes(a.rdx, &major).map_err(fault)?;
            Ok(0)
        }
        34 => {
            // IsCompressedFormat(out-bool32)
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            let compressed = matches!(items.get(&MT_SUBTYPE), Some(AttrValue::Guid(g)) if *g == VIDEO_H264 || *g == AUDIO_AAC);
            w32(m, a.rdx, u32::from(compressed))?;
            Ok(0)
        }
        20 => {
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            items.clear();
            Ok(0)
        }
        19 => {
            let key = read_guid(m, a.rdx)?;
            let items = media_store_items(s, a.rcx).ok_or(LIMIT)?;
            items.remove(&key);
            Ok(0)
        }
        _ => Ok(E_NOTIMPL),
    }
}

/// IMFByteStream methods over a bounded in-memory snapshot, slots 3..=17.
fn byte_stream_method(
    s: &mut MfState,
    a: &crate::imports::Win64Args,
    m: &mut GuestMemory,
    slot: usize,
) -> Result<u64, ExitReason> {
    match slot {
        3 => {
            // GetCapabilities(out): read/write/seekable in memory.
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            w32(m, a.rdx, 0x3 | 0x4 | 0x8 | 0x40000)?;
            Ok(0)
        }
        4 | 6 | 8 => {
            if a.rdx == 0 {
                return Ok(E_POINTER);
            }
            let ObjectKind::ByteStream {
                bytes, position, ..
            } = &s.objects.get(&a.rcx).ok_or(LIMIT)?.kind
            else {
                return Err(LIMIT);
            };
            let v = match slot {
                4 => bytes.len() as u64,
                6 => *position,
                _ => u64::from(*position >= bytes.len() as u64),
            };
            w64(m, a.rdx, v)?;
            Ok(0)
        }
        5 | 7 => {
            // SetLength / SetCurrentPosition
            let ObjectKind::ByteStream {
                bytes,
                position,
                closed,
            } = &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
            else {
                return Err(LIMIT);
            };
            if *closed {
                return Ok(MF_E_INVALIDREQUEST);
            }
            match slot {
                5 => {
                    let new_len = usize::try_from(a.rdx).map_err(|_| LIMIT)?;
                    if new_len > 64 * 1024 * 1024 {
                        return Ok(E_INVALIDARG);
                    }
                    bytes.resize(new_len, 0);
                    if *position > new_len as u64 {
                        *position = new_len as u64;
                    }
                }
                _ => {
                    if a.rdx > bytes.len() as u64 {
                        return Ok(E_INVALIDARG);
                    }
                    *position = a.rdx;
                }
            }
            Ok(0)
        }
        9 => {
            // Read(out, count, read-out)
            let out = a.rdx;
            let count = a.r8 as u32 as usize;
            let read_out = a.r9;
            if out == 0 {
                return Ok(E_POINTER);
            }
            if count > 16 * 1024 * 1024 {
                return Ok(E_INVALIDARG);
            }
            check(m, out, count.max(1))?;
            let ObjectKind::ByteStream {
                bytes,
                position,
                closed,
            } = &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
            else {
                return Err(LIMIT);
            };
            if *closed {
                return Ok(MF_E_INVALIDREQUEST);
            }
            let start = *position as usize;
            let available = bytes.len().saturating_sub(start);
            let amount = available.min(count);
            let chunk: Vec<u8> = bytes[start..start + amount].to_vec();
            m.write_bytes(out, &chunk).map_err(fault)?;
            *position += amount as u64;
            w32(m, read_out, amount as u32)?;
            Ok(0)
        }
        15..=17 => {
            // Seek / Flush / Close: memory streams seek by position write only.
            if slot == 17
                && let ObjectKind::ByteStream { closed, .. } =
                    &mut s.objects.get_mut(&a.rcx).ok_or(LIMIT)?.kind
            {
                *closed = true;
            }
            Ok(0)
        }
        _ => Ok(E_NOTIMPL),
    }
}

fn stream_index(index: u32, core: &ReaderCore) -> Option<u32> {
    match index {
        STREAM_VIDEO => Some(STREAM_VIDEO),
        STREAM_AUDIO if core.decoder.0.has_audio() => Some(STREAM_AUDIO),
        READER_FIRST_VIDEO => Some(STREAM_VIDEO),
        READER_FIRST_AUDIO if core.decoder.0.has_audio() => Some(STREAM_AUDIO),
        _ => None,
    }
}

/// Builds the attribute items describing the current decoded output format
/// of one stream. Video output is 32-bit RGB (the decoded BGRA payload is the
/// MFVideoFormat_RGB32 memory layout), audio is interleaved PCM16.
pub(crate) fn stream_type_items(
    core: &ReaderCore,
    stream: u32,
    native: bool,
) -> BTreeMap<[u8; 16], AttrValue> {
    let mut items = BTreeMap::new();
    if stream == STREAM_VIDEO {
        items.insert(MT_MAJOR, AttrValue::Guid(MEDIA_VIDEO));
        items.insert(
            MT_SUBTYPE,
            AttrValue::Guid(if native { VIDEO_H264 } else { VIDEO_RGB32 }),
        );
        if !native {
            let width = core.decoder.0.width().max(0) as u64;
            let height = core.decoder.0.height().max(0) as u64;
            if width != 0 && height != 0 {
                items.insert(MT_FRAME_SIZE, AttrValue::U64((width << 32) | height));
            }
            items.insert(MT_FRAME_RATE, AttrValue::U64((30u64 << 32) | 1));
        }
        items.insert(MT_INDEPENDENT, AttrValue::U32(1));
    } else {
        items.insert(MT_MAJOR, AttrValue::Guid(MEDIA_AUDIO));
        items.insert(
            MT_SUBTYPE,
            AttrValue::Guid(if native { AUDIO_AAC } else { AUDIO_PCM }),
        );
        let rate = core.decoder.0.audio_rate();
        let channels = core.decoder.0.audio_channels();
        if rate != 0 {
            items.insert(MT_RATE, AttrValue::U32(rate));
            items.insert(MT_CHANNELS, AttrValue::U32(channels));
            items.insert(MT_BITS, AttrValue::U32(16));
            items.insert(MT_ALIGN, AttrValue::U32(channels * 2));
            items.insert(MT_AVG, AttrValue::U32(rate * channels * 2));
        }
    }
    items
}

fn make_media_type(
    s: &mut MfState,
    m: &mut GuestMemory,
    items: BTreeMap<[u8; 16], AttrValue>,
) -> Result<u64, ExitReason> {
    let table = s.tables.media_type.clone();
    insert_object(
        s,
        m,
        &table,
        ObjectKind::MediaType(MediaTypeStore { items }),
    )
}

/// IMFSourceReader methods, slots 3..=12 after IUnknown.
fn reader_method(
    s: &mut MfState,
    a: &crate::imports::Win64Args,
    m: &mut GuestMemory,
    slot: usize,
) -> Result<u64, ExitReason> {
    // Validate the object identity once.
    if !matches!(
        s.objects.get(&a.rcx).map(|o| &o.kind),
        Some(ObjectKind::Reader(_))
    ) {
        return Err(LIMIT);
    }
    let index = a.rdx as u32;
    match slot {
        3 => {
            // GetStreamSelection(index, out)
            if a.r8 == 0 {
                return Ok(E_POINTER);
            }
            let core = reader_core(s, a.rcx)?;
            let Some(stream) = stream_index(index, core) else {
                return Ok(MF_E_INVALIDSTREAMNUMBER);
            };
            let selected = if stream == STREAM_VIDEO {
                core.video_selected
            } else {
                core.audio_selected
            };
            w32(m, a.r8, u32::from(selected))?;
            Ok(0)
        }
        4 => {
            // SetStreamSelection(index, bool)
            let core = reader_core_mut(s, a.rcx)?;
            let Some(stream) = stream_index(index, core) else {
                return Ok(MF_E_INVALIDSTREAMNUMBER);
            };
            let value = a.r8 as u32 != 0;
            if stream == STREAM_VIDEO {
                core.video_selected = value;
            } else {
                core.audio_selected = value;
            }
            Ok(0)
        }
        5 => {
            // GetNativeMediaType(index, type-index, out)
            let out = a.r9;
            if out == 0 {
                return Ok(E_POINTER);
            }
            check(m, out, 8)?;
            m.write_u64(out, 0).map_err(fault)?;
            if a.r8 as u32 != 0 {
                return Ok(E_NOINTERFACE.min(MF_E_INVALIDMEDIATYPE));
            }
            let items = {
                let core = reader_core(s, a.rcx)?;
                let Some(stream) = stream_index(index, core) else {
                    return Ok(MF_E_INVALIDSTREAMNUMBER);
                };
                stream_type_items(core, stream, true)
            };
            let p = make_media_type(s, m, items)?;
            m.write_u64(out, p).map_err(fault)?;
            Ok(0)
        }
        6 => {
            // GetCurrentMediaType(index, out)
            let out = a.r8;
            if out == 0 {
                return Ok(E_POINTER);
            }
            check(m, out, 8)?;
            m.write_u64(out, 0).map_err(fault)?;
            let items = {
                let core = reader_core(s, a.rcx)?;
                let Some(stream) = stream_index(index, core) else {
                    return Ok(MF_E_INVALIDSTREAMNUMBER);
                };
                stream_type_items(core, stream, false)
            };
            let p = make_media_type(s, m, items)?;
            m.write_u64(out, p).map_err(fault)?;
            Ok(0)
        }
        7 => {
            // SetCurrentMediaType(index, reserved, type)
            if a.r8 != 0 {
                return Ok(E_INVALIDARG);
            }
            let media_type = a.r9;
            let accepted = {
                let Some(MfObject {
                    kind: ObjectKind::MediaType(store),
                    ..
                }) = s.objects.get(&media_type)
                else {
                    return Ok(MF_E_INVALIDMEDIATYPE);
                };
                let subtype = store.items.get(&MT_SUBTYPE);
                let major = store.items.get(&MT_MAJOR);
                let core = reader_core(s, a.rcx)?;
                let Some(stream) = stream_index(index, core) else {
                    return Ok(MF_E_INVALIDSTREAMNUMBER);
                };
                match stream {
                    STREAM_VIDEO => {
                        matches!(major, Some(AttrValue::Guid(g)) if *g == MEDIA_VIDEO)
                            && matches!(subtype, Some(AttrValue::Guid(g)) if *g == VIDEO_RGB32 || *g == VIDEO_ARGB32)
                    }
                    _ => {
                        matches!(major, Some(AttrValue::Guid(g)) if *g == MEDIA_AUDIO)
                            && matches!(subtype, Some(AttrValue::Guid(g)) if *g == AUDIO_PCM || *g == AUDIO_FLOAT)
                    }
                }
            };
            // Bounded contract: only reader-created media type objects are
            // introspectable host-side (foreign COM objects cannot be read
            // without guest dispatch), so types from other object systems
            // are refused as invalid even when their content would match.
            // The decode output formats are fixed (32-bit RGB video, PCM16
            // audio), so negotiation validates rather than reconfigures.
            if !accepted {
                return Ok(MF_E_INVALIDMEDIATYPE);
            }
            // The decode output format is fixed; the negotiated type is a
            // validation contract only (PCM16/BGRA payloads, documented).
            Ok(0)
        }
        8 => {
            // SetCurrentPosition(guid-format, propvariant)
            if a.rdx == 0 || a.r8 == 0 {
                return Ok(E_POINTER);
            }
            let format = read_guid(m, a.rdx)?;
            // GUID_NULL is the all-zero time format: hundred-nanosecond units.
            if format != [0; 16] {
                return Ok(MF_E_INVALIDMEDIATYPE);
            }
            // PROPVARIANT: VT_I8 (20) at offset 0, 8-byte value at offset 8.
            let mut vt = [0; 2];
            m.read_bytes(a.r8, &mut vt).map_err(fault)?;
            if u16::from_le_bytes(vt) != 20 {
                return Ok(MF_E_INVALIDMEDIATYPE);
            }
            let target = m.read_u64(a.r8 + 8).map_err(fault)? as i64;
            if target < 0 {
                return Ok(E_INVALIDARG);
            }
            let target = target as u64;
            let core = reader_core_mut(s, a.rcx)?;
            let duration = core.decoder.0.duration_units();
            if target > duration {
                return Ok(E_INVALIDARG);
            }
            if core.decoder.0.seek(target).is_err() {
                return Ok(MF_E_INVALIDREQUEST);
            }
            core.video_done = false;
            core.audio_done = false;
            Ok(0)
        }
        9 => read_sample(s, a, m),
        10 => {
            // Flush(index): bounded synchronous decode has no pending output.
            let core = reader_core(s, a.rcx)?;
            if stream_index(index, core).is_none() && index != READER_ANY {
                return Ok(MF_E_INVALIDSTREAMNUMBER);
            }
            Ok(0)
        }
        12 => {
            // GetPresentationAttribute(guid-source, key, out-propvariant)
            if a.r8 == 0 || a.r9 == 0 {
                return Ok(E_POINTER);
            }
            let source = read_guid(m, a.rdx)?;
            if source != IID_MEDIA_SOURCE && source != UNKNOWN {
                return Ok(E_NOINTERFACE);
            }
            let key = read_guid(m, a.r8)?;
            if key != PD_DURATION {
                return Ok(MF_E_NOT_FOUND);
            }
            check(m, a.r9, 24)?;
            let core = reader_core(s, a.rcx)?;
            let duration = core.decoder.0.duration_units();
            // PROPVARIANT VT_UI8 (21): type at 0, value at offset 8.
            m.write_u16(a.r9, 21).map_err(fault)?;
            m.write_bytes(a.r9 + 2, &[0; 6]).map_err(fault)?;
            m.write_u64(a.r9 + 8, duration).map_err(fault)?;
            m.write_bytes(a.r9 + 16, &[0; 8]).map_err(fault)?;
            Ok(0)
        }
        _ => Ok(E_NOTIMPL),
    }
}

fn reader_core(s: &MfState, p: u64) -> Result<&ReaderCore, ExitReason> {
    match &s.objects.get(&p).ok_or(LIMIT)?.kind {
        ObjectKind::Reader(core) => Ok(core),
        _ => Err(LIMIT),
    }
}

fn reader_core_mut(s: &mut MfState, p: u64) -> Result<&mut ReaderCore, ExitReason> {
    match &mut s.objects.get_mut(&p).ok_or(LIMIT)?.kind {
        ObjectKind::Reader(core) => Ok(core),
        _ => Err(LIMIT),
    }
}

fn read_sample(
    s: &mut MfState,
    a: &crate::imports::Win64Args,
    m: &mut GuestMemory,
) -> Result<u64, ExitReason> {
    let index = a.rdx as u32;
    let control = a.r8 as u32;
    let out_stream = a.r9;
    let flags_out = a.get(4, m).map_err(ExitReason::MemoryFault)?;
    let time_out = a.get(5, m).map_err(ExitReason::MemoryFault)?;
    let sample_out = a.get(6, m).map_err(ExitReason::MemoryFault)?;
    if control != 0 {
        return Ok(E_NOTIMPL);
    }
    if flags_out == 0 || sample_out == 0 {
        return Ok(E_POINTER);
    }
    check(m, flags_out, 4)?;
    check(m, sample_out, 8)?;
    w32(m, out_stream, 0)?;
    w32(m, flags_out, 0)?;
    w64(m, time_out, 0)?;
    m.write_u64(sample_out, 0).map_err(fault)?;
    // Resolve the stream. ANY selects video while available, then audio.
    let (stream, eos) = {
        let core = reader_core(s, a.rcx)?;
        let resolved = if index == READER_ANY {
            if !core.video_done && core.video_selected {
                Some(STREAM_VIDEO)
            } else if !core.audio_done && core.audio_selected && core.decoder.0.has_audio() {
                Some(STREAM_AUDIO)
            } else {
                None
            }
        } else {
            stream_index(index, core)
        };
        match resolved {
            None => (u32::MAX, true),
            Some(stream) => {
                let selected = if stream == STREAM_VIDEO {
                    core.video_selected
                } else {
                    core.audio_selected
                };
                if !selected {
                    return Ok(MF_E_INVALIDREQUEST);
                }
                let done = if stream == STREAM_VIDEO {
                    core.video_done
                } else {
                    core.audio_done
                };
                (stream, done)
            }
        }
    };
    if stream == u32::MAX {
        // Every selected stream is exhausted.
        if index == READER_ANY {
            w32(m, flags_out, READERF_ENDOFSTREAM)?;
            return Ok(0);
        }
        return Ok(MF_E_INVALIDSTREAMNUMBER);
    }
    if eos {
        w32(m, flags_out, READERF_ENDOFSTREAM)?;
        w32(m, out_stream, stream)?;
        return Ok(0);
    }
    // Decode one unit and stage it into a fresh sample.
    let (payload, presentation, duration) = {
        let core = reader_core_mut(s, a.rcx)?;
        if stream == STREAM_VIDEO {
            match core.decoder.0.next_frame() {
                Ok(Some(frame)) => {
                    let mut pixels = vec![0; frame.width() * frame.height() * 4];
                    if frame.copy_pixels4(&mut pixels).is_err() {
                        return Ok(MF_E_INVALIDREQUEST);
                    }
                    (pixels, frame.presentation_units(), frame.duration_units())
                }
                Ok(None) => {
                    core.video_done = true;
                    w32(m, flags_out, READERF_ENDOFSTREAM)?;
                    w32(m, out_stream, STREAM_VIDEO)?;
                    return Ok(0);
                }
                Err(_) => return Ok(MF_E_INVALIDREQUEST),
            }
        } else {
            match core.decoder.0.next_audio() {
                Ok(Some(chunk)) => (chunk.pcm, chunk.presentation_units, chunk.duration_units),
                Ok(None) => {
                    core.audio_done = true;
                    w32(m, flags_out, READERF_ENDOFSTREAM)?;
                    w32(m, out_stream, STREAM_AUDIO)?;
                    return Ok(0);
                }
                Err(_) => return Ok(MF_E_INVALIDREQUEST),
            }
        }
    };
    if payload.len() > 64 * 1024 * 1024 {
        return Ok(E_OUTOFMEMORY);
    }
    // Stage the payload into one fresh memory buffer inside one fresh sample.
    let payload_addr = m
        .map_heap_allocation(PROCESS_HEAP, payload.len().max(1))
        .map_err(fault)?;
    if let Err(e) = m.write_bytes(payload_addr, &payload) {
        m.release_heap_allocation(PROCESS_HEAP, payload_addr);
        return Err(fault(e));
    }
    let len = payload.len() as u32;
    let buffer_table = s.tables.buffer.clone();
    let buffer = match insert_object(
        s,
        m,
        &buffer_table,
        ObjectKind::Buffer {
            data: payload_addr,
            max: len,
            len,
            locks: 0,
        },
    ) {
        Ok(p) => p,
        Err(e) => {
            m.release_heap_allocation(PROCESS_HEAP, payload_addr);
            return Err(e);
        }
    };
    let sample_table = s.tables.sample.clone();
    let sample = match insert_object(
        s,
        m,
        &sample_table,
        ObjectKind::Sample {
            buffers: vec![buffer],
            time: presentation,
            duration,
            flags: 0,
        },
    ) {
        Ok(p) => p,
        Err(e) => {
            release(s, m, buffer)?;
            return Err(e);
        }
    };
    // The creation reference transfers into the sample buffer list; the
    // sample releases it when the buffer is removed or the sample drops.
    w32(m, out_stream, stream)?;
    w64(m, time_out, presentation)?;
    m.write_u64(sample_out, sample).map_err(fault)?;
    Ok(0)
}

/// Registers one object's vtable methods as services and returns their
/// trampoline addresses in vtable order.
fn register_table(
    registry: &mut ImportRegistry,
    state: &Shared,
    service: &Arc<ServicesState>,
    names: &[&str],
    implement: impl Fn(
        &mut MfState,
        &crate::imports::Win64Args,
        &mut GuestMemory,
        usize,
    ) -> Result<u64, ExitReason>
    + Send
    + Sync
    + 'static,
) -> Vec<u64> {
    let implement = Arc::new(implement);
    for (slot, name) in names.iter().enumerate() {
        let s = Arc::clone(state);
        let implement = Arc::clone(&implement);
        registry.register_with_status(MOD, name, ServiceStatus::Partial, move |a, _, m| {
            if slot <= 2 {
                let mut s = s.lock().expect("MF objects");
                return match slot {
                    0 => query_interface(&mut s, m, a.rcx, a.rdx, a.r8),
                    1 => add_ref(&mut s, a.rcx),
                    _ => release(&mut s, m, a.rcx),
                };
            }
            let mut s = s.lock().expect("MF objects");
            implement(&mut s, a, m, slot)
        });
    }
    let _ = service;
    let tramp = registry.dynamic_trampolines();
    names
        .iter()
        .map(|name| {
            tramp.expose(
                registry
                    .service_index(MOD, name)
                    .expect("registered MF method"),
            )
        })
        .collect()
}

const BUFFER_NAMES: [&str; 8] = [
    "MfBufferQuery",
    "MfBufferAddRef",
    "MfBufferRelease",
    "MfBufferLock",
    "MfBufferUnlock",
    "MfBufferGetCurrentLength",
    "MfBufferSetCurrentLength",
    "MfBufferGetMaxLength",
];

/// IMFSample: IUnknown + 30 IMFAttributes slots + 14 sample slots.
fn sample_names() -> Vec<String> {
    let mut names = vec![
        "MfSampleQuery".to_owned(),
        "MfSampleAddRef".into(),
        "MfSampleRelease".into(),
    ];
    for i in 3..33 {
        names.push(format!("MfSampleAttribute{i}"));
    }
    for extra in [
        "GetSampleFlags",
        "SetSampleFlags",
        "GetSampleTime",
        "SetSampleTime",
        "GetSampleDuration",
        "SetSampleDuration",
        "GetBufferCount",
        "GetBufferByIndex",
        "ConvertToContiguousBuffer",
        "AddBuffer",
        "RemoveBufferByIndex",
        "RemoveAllBuffers",
        "GetTotalLength",
        "CopyToBuffer",
    ] {
        names.push(format!("MfSample{extra}"));
    }
    names
}

fn media_type_names() -> Vec<String> {
    let mut names = vec![
        "MfTypeQuery".to_owned(),
        "MfTypeAddRef".into(),
        "MfTypeRelease".into(),
    ];
    for i in 3..33 {
        names.push(format!("MfTypeAttribute{i}"));
    }
    for extra in [
        "GetMajorType",
        "IsCompressedFormat",
        "IsEqual",
        "GetRepresentation",
        "FreeRepresentation",
    ] {
        names.push(format!("MfType{extra}"));
    }
    names
}

const BYTE_STREAM_NAMES: [&str; 18] = [
    "MfStreamQuery",
    "MfStreamAddRef",
    "MfStreamRelease",
    "MfStreamGetCapabilities",
    "MfStreamGetLength",
    "MfStreamSetLength",
    "MfStreamGetCurrentPosition",
    "MfStreamSetCurrentPosition",
    "MfStreamIsEndOfStream",
    "MfStreamRead",
    "MfStreamBeginRead",
    "MfStreamEndRead",
    "MfStreamWrite",
    "MfStreamBeginWrite",
    "MfStreamEndWrite",
    "MfStreamSeek",
    "MfStreamFlush",
    "MfStreamClose",
];

const READER_NAMES: [&str; 13] = [
    "MfReaderQuery",
    "MfReaderAddRef",
    "MfReaderRelease",
    "MfReaderGetStreamSelection",
    "MfReaderSetStreamSelection",
    "MfReaderGetNativeMediaType",
    "MfReaderGetCurrentMediaType",
    "MfReaderSetCurrentMediaType",
    "MfReaderSetCurrentPosition",
    "MfReaderReadSample",
    "MfReaderFlush",
    "MfReaderGetServiceForStream",
    "MfReaderGetPresentationAttribute",
];

pub(super) fn register(registry: &mut ImportRegistry, service: &Arc<ServicesState>) {
    let state: Shared = Arc::new(Mutex::new(MfState::default()));

    let buffer = register_table(registry, &state, service, &BUFFER_NAMES, |s, a, m, slot| {
        buffer_method(s, a, m, slot)
    });
    let sample_refs: Vec<String> = sample_names();
    let sample_refs: Vec<&str> = sample_refs.iter().map(String::as_str).collect();
    let sample = register_table(registry, &state, service, &sample_refs, |s, a, m, slot| {
        sample_method(s, a, m, slot)
    });
    let type_refs: Vec<String> = media_type_names();
    let type_refs: Vec<&str> = type_refs.iter().map(String::as_str).collect();
    let media_type = register_table(registry, &state, service, &type_refs, |s, a, m, slot| {
        media_type_method(s, a, m, slot)
    });
    let byte_stream = register_table(
        registry,
        &state,
        service,
        &BYTE_STREAM_NAMES,
        |s, a, m, slot| byte_stream_method(s, a, m, slot),
    );
    let reader = register_table(
        registry,
        &state,
        service,
        &READER_NAMES,
        move |s, a, m, slot| reader_method(s, a, m, slot),
    );
    {
        let mut s = state.lock().expect("MF objects");
        s.tables = ObjectTables {
            buffer,
            sample,
            media_type,
            byte_stream,
            reader,
        };
    }

    register_factories(registry, &state, service);
}

/// Creates one memory buffer object with a zeroed guest heap payload.
fn create_memory_buffer(
    s: &mut MfState,
    m: &mut GuestMemory,
    max: u64,
    out: u64,
) -> Result<u64, ExitReason> {
    if out == 0 {
        return Ok(E_POINTER);
    }
    m.write_u64(out, 0).map_err(fault)?;
    if max == 0 || max > 64 * 1024 * 1024 {
        return Ok(E_INVALIDARG);
    }
    let data = match m.map_heap_allocation(PROCESS_HEAP, max as usize) {
        Ok(p) => p,
        Err(_) => return Ok(E_OUTOFMEMORY),
    };
    let table = s.tables.buffer.clone();
    let result = insert_object(
        s,
        m,
        &table,
        ObjectKind::Buffer {
            data,
            max: max as u32,
            len: 0,
            locks: 0,
        },
    );
    match result {
        Ok(p) => {
            m.write_u64(out, p).map_err(fault)?;
            Ok(0)
        }
        Err(e) => {
            m.release_heap_allocation(PROCESS_HEAP, data);
            Err(e)
        }
    }
}

/// Resolves one guest URL string against the synthetic VFS and returns the
/// file bytes. Only `C:`/`P:` absolute paths without traversal are admitted.
fn vfs_file_bytes(
    service: &Arc<ServicesState>,
    units: &[u16],
) -> Result<std::result::Result<Vec<u8>, u64>, ExitReason> {
    let Ok(path) = String::from_utf16(units) else {
        return Ok(Err(E_INVALIDARG));
    };
    if path.contains("://") || path.contains("..") {
        return Ok(Err(E_ACCESSDENIED));
    }
    let lower = path.to_ascii_lowercase();
    if !(lower.starts_with("c:\\") || lower.starts_with("p:\\")) {
        return Ok(Err(ERROR_PATH_NOT_FOUND));
    }
    let Some(key) = super::ObjectState::drive_path(path.as_bytes()) else {
        return Ok(Err(ERROR_PATH_NOT_FOUND));
    };
    let objects = service.objects.lock().expect("guest object state");
    match objects.drive_file_bytes(&key) {
        Some(bytes) if bytes.len() <= 64 * 1024 * 1024 => Ok(Ok(bytes)),
        Some(_) => Ok(Err(E_OUTOFMEMORY)),
        None => Ok(Err(ERROR_FILE_NOT_FOUND)),
    }
}

/// Writes media bytes to a bounded unique scratch file for the native
/// decoder and returns its path. The scratch file is deleted when the
/// owning reader object is released.
fn scratch_file(bytes: &[u8]) -> Result<std::path::PathBuf, u64> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("xenora-mf-{}-{id}.mp4", std::process::id()));
    match std::fs::write(&path, bytes) {
        Ok(()) => Ok(path),
        Err(_) => Err(E_OUTOFMEMORY),
    }
}

fn open_reader_on_bytes(
    s: &mut MfState,
    m: &mut GuestMemory,
    bytes: &[u8],
) -> Result<std::result::Result<u64, u64>, ExitReason> {
    let scratch = match scratch_file(bytes) {
        Ok(path) => path,
        Err(hresult) => return Ok(Err(hresult)),
    };
    let decoder = match NativeAvDecoder::open(&scratch) {
        Ok(decoder) => decoder,
        Err(_) => {
            let _ = std::fs::remove_file(&scratch);
            return Ok(Err(MF_E_INVALIDMEDIATYPE));
        }
    };
    let table = s.tables.reader.clone();
    let core = ReaderCore {
        decoder: DecoderCell(decoder),
        scratch,
        video_selected: true,
        audio_selected: true,
        video_done: false,
        audio_done: false,
    };
    match insert_object(s, m, &table, ObjectKind::Reader(Box::new(core))) {
        Ok(p) => Ok(Ok(p)),
        Err(e) => Err(e),
    }
}

fn register_factories(registry: &mut ImportRegistry, state: &Shared, service: &Arc<ServicesState>) {
    // mfplat.dll object factories.
    for (symbol, aligned) in [
        ("MFCreateMemoryBuffer", false),
        ("MFCreateAlignedMemoryBuffer", true),
    ] {
        let s = Arc::clone(state);
        registry.register_with_status(MFPLAT, symbol, ServiceStatus::Partial, move |a, _, m| {
            if aligned && a.rdx as u32 != 0 && !(a.rdx as u32).is_power_of_two() {
                return Ok(E_INVALIDARG);
            }
            let out = if aligned { a.r8 } else { a.rdx };
            let mut s = s.lock().expect("MF objects");
            create_memory_buffer(&mut s, m, a.rcx, out)
        });
    }
    {
        let s = Arc::clone(state);
        registry.register_with_status(
            MFPLAT,
            "MFCreateSample",
            ServiceStatus::Partial,
            move |a, _, m| {
                if a.rcx == 0 {
                    return Ok(E_POINTER);
                }
                m.write_u64(a.rcx, 0).map_err(fault)?;
                let mut s = s.lock().expect("MF objects");
                let table = s.tables.sample.clone();
                let p = insert_object(
                    &mut s,
                    m,
                    &table,
                    ObjectKind::Sample {
                        buffers: Vec::new(),
                        time: 0,
                        duration: 0,
                        flags: 0,
                    },
                )?;
                m.write_u64(a.rcx, p).map_err(fault)?;
                Ok(0)
            },
        );
    }
    {
        // MFCreateFile: byte stream over a synthetic-VFS file snapshot.
        let s = Arc::clone(state);
        let svc = Arc::clone(service);
        registry.register_with_status(
            MFPLAT,
            "MFCreateFile",
            ServiceStatus::Partial,
            move |a, _, m| {
                let out =
                    crate::imports::Win64Args::get(a, 4, m).map_err(ExitReason::MemoryFault)?;
                if out == 0 {
                    return Ok(E_POINTER);
                }
                m.write_u64(out, 0).map_err(fault)?;
                let Some(units) = wide_string(m, a.r9)? else {
                    return Ok(E_POINTER);
                };
                match vfs_file_bytes(&svc, &units)? {
                    Err(hresult) => Ok(hresult),
                    Ok(bytes) => {
                        let mut s = s.lock().expect("MF objects");
                        let table = s.tables.byte_stream.clone();
                        let p = insert_object(
                            &mut s,
                            m,
                            &table,
                            ObjectKind::ByteStream {
                                bytes,
                                position: 0,
                                closed: false,
                            },
                        )?;
                        m.write_u64(out, p).map_err(fault)?;
                        Ok(0)
                    }
                }
            },
        );
    }
    {
        // MFCreateMFByteStreamOnStream: no guest IStream model exists.
        registry.register_with_status(
            MFPLAT,
            "MFCreateMFByteStreamOnStream",
            ServiceStatus::Stub,
            |_, _, _| Ok(E_NOTIMPL),
        );
    }
    // mfreadwrite.dll factories.
    {
        let s = Arc::clone(state);
        let svc = Arc::clone(service);
        registry.register_with_status(
            MFREADWRITE,
            "MFCreateSourceReaderFromURL",
            ServiceStatus::Partial,
            move |a, _, m| {
                if a.r8 == 0 {
                    return Ok(E_POINTER);
                }
                m.write_u64(a.r8, 0).map_err(fault)?;
                if a.rdx != 0 {
                    // Attribute-controlled reader configuration is not modeled.
                    return Ok(E_NOTIMPL);
                }
                let Some(units) = wide_string(m, a.rcx)? else {
                    return Ok(E_POINTER);
                };
                match vfs_file_bytes(&svc, &units)? {
                    Err(hresult) => Ok(hresult),
                    Ok(bytes) => {
                        let mut s = s.lock().expect("MF objects");
                        match open_reader_on_bytes(&mut s, m, &bytes)? {
                            Err(hresult) => Ok(hresult),
                            Ok(p) => {
                                m.write_u64(a.r8, p).map_err(fault)?;
                                Ok(0)
                            }
                        }
                    }
                }
            },
        );
    }
    {
        let s = Arc::clone(state);
        registry.register_with_status(
            MFREADWRITE,
            "MFCreateSourceReaderFromByteStream",
            ServiceStatus::Partial,
            move |a, _, m| {
                if a.r8 == 0 {
                    return Ok(E_POINTER);
                }
                m.write_u64(a.r8, 0).map_err(fault)?;
                if a.rdx != 0 {
                    return Ok(E_NOTIMPL);
                }
                let bytes = {
                    let s = s.lock().expect("MF objects");
                    match s.objects.get(&a.rcx).map(|o| &o.kind) {
                        Some(ObjectKind::ByteStream { bytes, closed, .. }) if !closed => {
                            Some(bytes.clone())
                        }
                        Some(ObjectKind::ByteStream { .. }) => None,
                        _ => None,
                    }
                };
                let Some(bytes) = bytes else {
                    return Ok(E_INVALIDARG);
                };
                let mut s = s.lock().expect("MF objects");
                match open_reader_on_bytes(&mut s, m, &bytes)? {
                    Err(hresult) => Ok(hresult),
                    Ok(p) => {
                        m.write_u64(a.r8, p).map_err(fault)?;
                        Ok(0)
                    }
                }
            },
        );
    }
}

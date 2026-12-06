// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded process-local structured storage over the synthetic C: drive and
//! process-heap HGLOBAL blocks. The vtable layout follows public objidl.h.

use super::{ObjectState, ServicesState, com, files::DriveEntry};
use crate::cpu::ExitReason;
use crate::imports::{ImportRegistry, ServiceStatus};
use crate::memory::{GuestMemory, PROCESS_HEAP};
use crate::runtime::ServiceContext;
use std::collections::BTreeMap;
use std::sync::Arc;
use xenora_cfb::{Document, Entry, Error, Id, Kind, Version};

const MODULE: &str = "xenora_ole_storage.dll";
const MAX_OBJECTS: usize = 1024;
const MAX_DOCUMENTS: usize = 8;
const MAX_IMAGE: usize = 16 * 1024 * 1024;
const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_INVALIDARG: u32 = 0x80070057;
const E_POINTER: u32 = 0x8000_4003;
const E_OUTOFMEMORY: u32 = 0x8007_000e;
const INVALID_FUNCTION: u32 = 0x8003_0001;
const NOT_FOUND: u32 = 0x8003_0002;
const ACCESS_DENIED: u32 = 0x8003_0005;
const INVALID_POINTER: u32 = 0x8003_0009;
const MEDIUM_FULL: u32 = 0x8003_0070;
const EXISTS: u32 = 0x8003_0050;
const INVALID_HEADER: u32 = 0x8003_00fb;
const INVALID_NAME: u32 = 0x8003_00fc;
const INVALID_FLAG: u32 = 0x8003_00ff;
const REVERTED: u32 = 0x8003_0102;
const SHARE_VIOLATION: u32 = 0x8003_0020;
const CREATE: u32 = 0x1000;
const TRANSACTED: u32 = 0x10000;
const SHARE_EXCLUSIVE: u32 = 0x10;
const STAT_NONAME: u32 = 1;

type Hr<T = ()> = Result<T, u32>;

fn cfb(error: Error) -> u32 {
    match error {
        Error::InvalidName => INVALID_NAME,
        Error::NotFound => NOT_FOUND,
        Error::Exists => EXISTS,
        Error::Limit => MEDIUM_FULL,
        Error::InvalidKind => INVALID_FUNCTION,
        _ => INVALID_HEADER,
    }
}

fn result(value: Hr<u32>) -> Result<i32, ExitReason> {
    Ok(value.unwrap_or_else(|error| error) as i32)
}

fn iid(number: u8) -> [u8; 16] {
    [number, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46]
}

fn read_guid(memory: &GuestMemory, address: u64) -> Hr<[u8; 16]> {
    let mut bytes = [0; 16];
    memory
        .read_bytes(address, &mut bytes)
        .map_err(|_| INVALID_POINTER)?;
    Ok(bytes)
}

fn read_name(memory: &GuestMemory, address: u64, max: usize) -> Hr<Vec<u16>> {
    if address == 0 {
        return Err(INVALID_POINTER);
    }
    let mut name = Vec::new();
    for index in 0..=max {
        let ptr = address
            .checked_add(index as u64 * 2)
            .ok_or(INVALID_POINTER)?;
        let unit = memory.read_u16(ptr).map_err(|_| INVALID_POINTER)?;
        if unit == 0 {
            return Ok(name);
        }
        if index == max {
            return Err(INVALID_NAME);
        }
        name.push(unit);
    }
    Err(INVALID_NAME)
}

fn path(memory: &GuestMemory, address: u64) -> Hr<String> {
    let name = String::from_utf16(&read_name(memory, address, 260)?).map_err(|_| INVALID_NAME)?;
    if !name.get(..3).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case("c:\\") || prefix.eq_ignore_ascii_case("c:/")
    }) {
        return Err(INVALID_NAME);
    }
    let path = ObjectState::drive_path(name.as_bytes()).ok_or(INVALID_NAME)?;
    if path.is_empty() || path.contains(':') {
        return Err(INVALID_NAME);
    }
    Ok(path)
}

fn output(memory: &mut GuestMemory, address: u64) -> Hr {
    if address == 0 {
        return Err(E_POINTER);
    }
    memory.write_u64(address, 0).map_err(|_| INVALID_POINTER)
}
fn put64(memory: &mut GuestMemory, address: u64, value: u64) -> Hr {
    if address != 0 {
        memory
            .write_u64(address, value)
            .map_err(|_| INVALID_POINTER)?;
    }
    Ok(())
}
fn put32(memory: &mut GuestMemory, address: u64, value: u32) -> Hr {
    if address != 0 {
        memory
            .write_u32(address, value)
            .map_err(|_| INVALID_POINTER)?;
    }
    Ok(())
}
fn read_bytes(memory: &GuestMemory, address: u64, size: usize) -> Hr<Vec<u8>> {
    if size > MAX_IMAGE {
        return Err(MEDIUM_FULL);
    }
    let mut bytes = vec![0; size];
    if size != 0 {
        memory
            .read_bytes(address, &mut bytes)
            .map_err(|_| INVALID_POINTER)?;
    }
    Ok(bytes)
}
fn can_read(mode: u32) -> bool {
    mode & 3 != 1
}
fn can_write(mode: u32) -> bool {
    mode & 3 != 0
}
fn check_mode(mode: u32, create: bool, root: bool) -> Hr {
    let allowed = 3 | 0x70 | if create { CREATE } else { 0 } | if root { TRANSACTED } else { 0 };
    if mode & !allowed != 0 || mode & 3 == 3 || !matches!(mode & 0x70, 0x10 | 0x20 | 0x30 | 0x40) {
        return Err(INVALID_FLAG);
    }
    if !root && mode & 0x70 != SHARE_EXCLUSIVE {
        return Err(INVALID_FLAG);
    }
    if create && !can_write(mode) {
        return Err(ACCESS_DENIED);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Backing {
    File(String),
    Lock(u64),
}
struct Session {
    current: Document,
    committed: Document,
    backing: Backing,
    mode: u32,
    generation: u64,
    serial: u64,
    pending_times: [Option<u64>; 3],
}
#[derive(Clone, Copy)]
struct Element {
    root: u64,
    root_serial: u64,
    id: Id,
    generation: u64,
    parent: Option<(u64, u64)>,
    mode: u32,
}
#[derive(Clone)]
struct StatSnapshot {
    entry: Entry,
    size: u64,
}
impl StatSnapshot {
    fn new(entry: &Entry) -> Self {
        Self {
            size: entry.data.len() as u64,
            entry: Entry {
                name: entry.name.clone(),
                parent: entry.parent,
                kind: entry.kind,
                clsid: entry.clsid,
                created: entry.created,
                modified: entry.modified,
                state_bits: entry.state_bits,
                data: Vec::new(),
            },
        }
    }
}
#[derive(Clone)]
enum Data {
    Storage(Element),
    Stream(Element, u64),
    LockBytes {
        base: u64,
        size: usize,
        delete: bool,
    },
    Enum {
        element: Element,
        entries: Arc<[StatSnapshot]>,
        position: usize,
    },
}
impl Data {
    fn interface(&self) -> Interface {
        match self {
            Self::Storage(_) => Interface::Storage,
            Self::Stream(..) => Interface::Stream,
            Self::LockBytes { .. } => Interface::Lock,
            Self::Enum { .. } => Interface::Enum,
        }
    }
    fn element(&self) -> Option<Element> {
        match self {
            Self::Storage(element) | Self::Stream(element, _) | Self::Enum { element, .. } => {
                Some(*element)
            }
            _ => None,
        }
    }
}
struct Object {
    refs: u32,
    data: Data,
    serial: u64,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Interface {
    Storage,
    Stream,
    Lock,
    Enum,
}
impl Interface {
    fn iid(self) -> u8 {
        match self {
            Self::Storage => 0x0b,
            Self::Stream => 0x0c,
            Self::Lock => 0x0a,
            Self::Enum => 0x0d,
        }
    }
    fn slots(self) -> &'static [(&'static str, usize)] {
        match self {
            Self::Storage => &[
                ("CreateStream", 5),
                ("OpenStream", 5),
                ("CreateStorage", 5),
                ("OpenStorage", 6),
                ("CopyTo", 4),
                ("MoveElementTo", 4),
                ("Commit", 1),
                ("Revert", 0),
                ("EnumElements", 4),
                ("DestroyElement", 1),
                ("RenameElement", 2),
                ("SetElementTimes", 4),
                ("SetClass", 1),
                ("SetStateBits", 2),
                ("Stat", 2),
            ],
            Self::Stream => &[
                ("Read", 3),
                ("Write", 3),
                ("Seek", 3),
                ("SetSize", 1),
                ("CopyTo", 4),
                ("Commit", 1),
                ("Revert", 0),
                ("LockRegion", 3),
                ("UnlockRegion", 3),
                ("Stat", 2),
                ("Clone", 1),
            ],
            Self::Lock => &[
                ("ReadAt", 4),
                ("WriteAt", 4),
                ("Flush", 0),
                ("SetSize", 1),
                ("LockRegion", 3),
                ("UnlockRegion", 3),
                ("Stat", 2),
            ],
            Self::Enum => &[("Next", 3), ("Skip", 1), ("Reset", 0), ("Clone", 1)],
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Storage => "Storage",
            Self::Stream => "Stream",
            Self::Lock => "LockBytes",
            Self::Enum => "EnumStatStg",
        }
    }
}

#[derive(Default)]
pub(crate) struct OleStorage {
    heap: Option<u64>,
    vtables: BTreeMap<Interface, Vec<u64>>,
    objects: BTreeMap<u64, Object>,
    sessions: BTreeMap<u64, Session>,
    next_serial: u64,
}
impl OleStorage {
    fn allocate(&mut self, memory: &mut GuestMemory, data: Data) -> Hr<u64> {
        if self.objects.len() >= MAX_OBJECTS {
            return Err(E_OUTOFMEMORY);
        }
        self.next_serial = self.next_serial.checked_add(1).ok_or(E_OUTOFMEMORY)?;
        let heap = match self.heap.filter(|heap| memory.has_heap(*heap)) {
            Some(heap) => heap,
            None => {
                let heap = memory.create_private_heap(0).ok_or(E_OUTOFMEMORY)?;
                self.heap = Some(heap);
                heap
            }
        };
        let slots = self
            .vtables
            .get(&data.interface())
            .ok_or(INVALID_FUNCTION)?;
        let address = memory
            .map_heap_allocation(heap, 8 + slots.len() * 8)
            .map_err(|_| E_OUTOFMEMORY)?;
        let image: Vec<u8> = std::iter::once(address + 8)
            .chain(slots.iter().copied())
            .flat_map(u64::to_le_bytes)
            .collect();
        if memory.write_bytes(address, &image).is_err() {
            memory.release_heap_allocation(heap, address);
            return Err(INVALID_POINTER);
        }
        self.objects.insert(
            address,
            Object {
                refs: 1,
                data,
                serial: self.next_serial,
            },
        );
        Ok(address)
    }
    fn add_ref(&mut self, address: u64) -> Hr<u32> {
        let object = self.objects.get_mut(&address).ok_or(REVERTED)?;
        object.refs = object.refs.checked_add(1).ok_or(E_OUTOFMEMORY)?;
        Ok(object.refs)
    }
    fn release(&mut self, memory: &mut GuestMemory, address: u64) -> Hr<u32> {
        let object = self.objects.get_mut(&address).ok_or(REVERTED)?;
        object.refs -= 1;
        if object.refs != 0 {
            return Ok(object.refs);
        }
        let object = self.objects.remove(&address).ok_or(REVERTED)?;
        if let Some(session) = self.sessions.remove(&address)
            && let Backing::Lock(lock) = session.backing
        {
            self.release(memory, lock)?;
        }
        if let Data::LockBytes {
            base, delete: true, ..
        } = object.data
        {
            memory.release_heap_allocation(PROCESS_HEAP, base);
        }
        memory.release_heap_allocation(self.heap.ok_or(REVERTED)?, address);
        Ok(0)
    }
    fn data(&self, address: u64) -> Hr<Data> {
        let data = self.objects.get(&address).ok_or(REVERTED)?.data.clone();
        if let Some(element) = data.element() {
            self.session(element)?;
        }
        Ok(data)
    }
    fn session(&self, element: Element) -> Hr<&Session> {
        let session = self.sessions.get(&element.root).ok_or(REVERTED)?;
        if element.root_serial != session.serial
            || element.parent.is_some() && element.generation != session.generation
        {
            return Err(REVERTED);
        }
        let mut parent = element.parent;
        for _ in 0..MAX_OBJECTS {
            let Some((address, serial)) = parent else {
                session.current.entry(element.id).map_err(|_| REVERTED)?;
                return Ok(session);
            };
            let upstream = self
                .objects
                .get(&address)
                .filter(|o| o.serial == serial)
                .and_then(|o| o.data.element())
                .ok_or(REVERTED)?;
            if upstream.root_serial != element.root_serial
                || (upstream.parent.is_some() && upstream.generation != session.generation)
                || session.current.entry(upstream.id).is_err()
            {
                return Err(REVERTED);
            }
            parent = upstream.parent;
        }
        Err(REVERTED)
    }
    fn backing_bytes(
        &self,
        state: &ServicesState,
        memory: &GuestMemory,
        backing: &Backing,
    ) -> Hr<Vec<u8>> {
        match backing {
            Backing::File(path) => {
                let objects = state.objects.lock().expect("synthetic drive");
                match objects.drive_entry(path) {
                    DriveEntry::File => objects.drive_file_bytes(path).ok_or(INVALID_HEADER),
                    DriveEntry::Missing { .. } => Err(NOT_FOUND),
                    _ => Err(ACCESS_DENIED),
                }
            }
            Backing::Lock(address) => {
                let Data::LockBytes { base, size, .. } =
                    self.objects.get(address).ok_or(INVALID_POINTER)?.data
                else {
                    return Err(INVALID_POINTER);
                };
                read_bytes(memory, base, size)
            }
        }
    }
    fn replace_backing(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        backing: &Backing,
        bytes: &[u8],
        create: bool,
    ) -> Hr {
        if bytes.len() > MAX_IMAGE {
            return Err(MEDIUM_FULL);
        }
        match backing {
            Backing::File(path) => state
                .objects
                .lock()
                .expect("synthetic drive")
                .replace_cfb_file(path, bytes, create),
            Backing::Lock(address) => self.replace_lock(memory, *address, bytes),
        }
    }
    fn replace_lock(&mut self, memory: &mut GuestMemory, address: u64, bytes: &[u8]) -> Hr {
        let object = self.objects.get_mut(&address).ok_or(INVALID_POINTER)?;
        let Data::LockBytes { base, size, .. } = &mut object.data else {
            return Err(INVALID_POINTER);
        };
        if memory.heap_allocation_size(PROCESS_HEAP, *base).is_none() {
            return Err(INVALID_POINTER);
        }
        let new = memory
            .resize_heap_allocation(PROCESS_HEAP, *base, bytes.len().max(1), false)
            .map_err(|_| MEDIUM_FULL)?;
        *base = new;
        *size = bytes.len();
        memory.write_bytes(new, bytes).map_err(|_| INVALID_POINTER)
    }
    #[allow(clippy::too_many_arguments)]
    fn open(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        backing: Backing,
        mode: u32,
        create: bool,
        version: Version,
        out: u64,
    ) -> Hr<u32> {
        output(memory, out)?;
        check_mode(mode, create, true)?;
        let backing = match backing {
            Backing::File(path) => Backing::File(
                state
                    .objects
                    .lock()
                    .expect("synthetic drive")
                    .cfb_canonical_path(&path),
            ),
            lock => lock,
        };
        if self.sessions.len() >= MAX_DOCUMENTS {
            return Err(E_OUTOFMEMORY);
        }
        if self
            .sessions
            .values()
            .any(|session| session.backing == backing)
        {
            return Err(SHARE_VIOLATION);
        }
        let existing = self.backing_bytes(state, memory, &backing).ok();
        let backing_exists = match &backing {
            Backing::File(path) => matches!(
                state
                    .objects
                    .lock()
                    .expect("synthetic drive")
                    .drive_entry(path),
                DriveEntry::File
            ),
            Backing::Lock(_) => existing.as_ref().is_some_and(|bytes| !bytes.is_empty()),
        };
        let document = if create {
            if let Backing::File(path) = &backing {
                let objects = state.objects.lock().expect("synthetic drive");
                match objects.drive_entry(path) {
                    DriveEntry::File if mode & CREATE == 0 => return Err(EXISTS),
                    DriveEntry::File if objects.drive_is_readonly(path) => {
                        return Err(ACCESS_DENIED);
                    }
                    DriveEntry::File | DriveEntry::Missing { parent: true } => (),
                    DriveEntry::Missing { parent: false } => return Err(NOT_FOUND),
                    _ => return Err(ACCESS_DENIED),
                }
            } else if mode & CREATE == 0 && !self.backing_bytes(state, memory, &backing)?.is_empty()
            {
                return Err(EXISTS);
            }
            Document::new(version)
        } else {
            let bytes = self.backing_bytes(state, memory, &backing)?;
            Document::decode(&bytes).map_err(|_| INVALID_HEADER)?
        };
        if let Backing::File(path) = &backing
            && can_write(mode)
            && state
                .objects
                .lock()
                .expect("synthetic drive")
                .drive_is_readonly(path)
        {
            return Err(ACCESS_DENIED);
        }
        let root = self.allocate(
            memory,
            Data::Storage(Element {
                root: 0,
                root_serial: 0,
                id: 0,
                generation: 0,
                parent: None,
                mode,
            }),
        )?;
        if create && !(mode & TRANSACTED != 0 && backing_exists) {
            let installed = document
                .encode()
                .map_err(cfb)
                .and_then(|bytes| self.replace_backing(state, memory, &backing, &bytes, true));
            if let Err(error) = installed {
                self.release(memory, root)?;
                return Err(error);
            }
        }
        if let Backing::Lock(address) = backing {
            self.add_ref(address)?;
        }
        let serial = self.objects.get(&root).ok_or(REVERTED)?.serial;
        self.objects.get_mut(&root).ok_or(REVERTED)?.data = Data::Storage(Element {
            root,
            root_serial: serial,
            id: 0,
            generation: 0,
            parent: None,
            mode,
        });
        let committed = if create && mode & TRANSACTED != 0 {
            existing
                .as_ref()
                .and_then(|bytes| Document::decode(bytes).ok())
                .unwrap_or_else(|| document.clone())
        } else {
            document.clone()
        };
        self.sessions.insert(
            root,
            Session {
                committed,
                current: document,
                backing,
                mode,
                generation: 0,
                serial,
                pending_times: [None; 3],
            },
        );
        put64(memory, out, root)?;
        Ok(S_OK)
    }
    fn change<T>(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        element: Element,
        action: impl FnOnce(&mut Document) -> Hr<T>,
    ) -> Hr<T> {
        let session = self.session(element)?;
        if !can_write(element.mode) || !can_write(session.mode) {
            return Err(ACCESS_DENIED);
        }
        let mut candidate = session.current.clone();
        let value = action(&mut candidate)?;
        let bytes = candidate.encode().map_err(cfb)?;
        if bytes.len() > MAX_IMAGE {
            return Err(MEDIUM_FULL);
        }
        let direct = session.mode & TRANSACTED == 0;
        if direct {
            let backing = session.backing.clone();
            self.replace_backing(state, memory, &backing, &bytes, false)?;
        }
        let session = self.sessions.get_mut(&element.root).ok_or(REVERTED)?;
        if direct {
            session.committed = candidate.clone();
        }
        session.current = candidate;
        Ok(value)
    }
    fn commit(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        element: Element,
        flag: u32,
    ) -> Hr<u32> {
        if flag > 1 {
            return Err(INVALID_FLAG);
        }
        let session = self.session(element)?;
        if !can_write(element.mode) {
            return Err(ACCESS_DENIED);
        }
        if session.mode & TRANSACTED != 0 && element.parent.is_none() {
            let backing = session.backing.clone();
            let bytes = session.current.encode().map_err(cfb)?;
            let pending_times = session.pending_times;
            if let Backing::File(path) = &backing {
                let mut drive = state.objects.lock().expect("synthetic drive");
                drive.replace_cfb_file(path, &bytes, false)?;
                drive.set_cfb_times(path, pending_times)?;
            } else {
                self.replace_backing(state, memory, &backing, &bytes, false)?;
            }
            let session = self.sessions.get_mut(&element.root).ok_or(REVERTED)?;
            session.committed = session.current.clone();
            session.pending_times = [None; 3];
        }
        Ok(S_OK)
    }
    fn revert(&mut self, element: Element) -> Hr<u32> {
        let session = self.session(element)?;
        if session.mode & TRANSACTED != 0 && element.parent.is_none() {
            let session = self.sessions.get_mut(&element.root).ok_or(REVERTED)?;
            session.generation = session.generation.checked_add(1).ok_or(MEDIUM_FULL)?;
            session.current = session.committed.clone();
            session.pending_times = [None; 3];
        }
        Ok(S_OK)
    }
}

fn alloc_name(state: &ServicesState, memory: &mut GuestMemory, name: &[u16]) -> Hr<u64> {
    let heap = com::task_heap(state, memory).ok_or(E_OUTOFMEMORY)?;
    let bytes: Vec<u8> = name
        .iter()
        .copied()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let ptr = memory
        .map_heap_allocation(heap, bytes.len())
        .map_err(|_| E_OUTOFMEMORY)?;
    if memory.write_bytes(ptr, &bytes).is_err() {
        memory.release_heap_allocation(heap, ptr);
        return Err(INVALID_POINTER);
    }
    Ok(ptr)
}
fn stat_image(entry: Option<&Entry>, mode: u32, size: u64, kind: u32, name: u64) -> [u8; 80] {
    let mut stat = [0; 80];
    stat[..8].copy_from_slice(&name.to_le_bytes());
    stat[8..12].copy_from_slice(&kind.to_le_bytes());
    stat[16..24].copy_from_slice(&size.to_le_bytes());
    stat[48..52].copy_from_slice(&mode.to_le_bytes());
    if let Some(entry) = entry {
        stat[24..32].copy_from_slice(&entry.modified.to_le_bytes());
        stat[32..40].copy_from_slice(&entry.created.to_le_bytes());
        stat[56..72].copy_from_slice(&entry.clsid);
        stat[72..76].copy_from_slice(&entry.state_bits.to_le_bytes());
    }
    stat
}
#[allow(clippy::too_many_arguments)]
fn write_stat(
    state: &ServicesState,
    memory: &mut GuestMemory,
    entry: Option<&Entry>,
    name: &[u16],
    mode: u32,
    size: u64,
    kind: u32,
    out: u64,
    flags: u32,
) -> Hr<u32> {
    if flags > STAT_NONAME {
        return Err(INVALID_FLAG);
    }
    memory.check_write(out, 80).map_err(|_| INVALID_POINTER)?;
    let ptr = if flags == 0 && !name.is_empty() {
        alloc_name(state, memory, name)?
    } else {
        0
    };
    memory
        .write_bytes(out, &stat_image(entry, mode, size, kind, ptr))
        .map_err(|_| INVALID_POINTER)?;
    Ok(S_OK)
}
fn time_value(memory: &GuestMemory, ptr: u64) -> Hr<Option<u64>> {
    if ptr == 0 {
        Ok(None)
    } else {
        memory.read_u64(ptr).map(Some).map_err(|_| INVALID_POINTER)
    }
}
fn copy_entry(
    source: &Document,
    id: Id,
    dest: &mut Document,
    parent: Id,
    name: Vec<u16>,
    depth: usize,
    merge: bool,
) -> Hr<Id> {
    if depth > 128 {
        return Err(MEDIUM_FULL);
    }
    let entry = source.entry(id).map_err(cfb)?;
    let new = if merge {
        match dest.find(parent, &name) {
            Ok(existing) if dest.entry(existing).map_err(cfb)?.kind == entry.kind => existing,
            Ok(_) => return Err(INVALID_FUNCTION),
            Err(Error::NotFound) => dest.create(parent, name, entry.kind).map_err(cfb)?,
            Err(error) => return Err(cfb(error)),
        }
    } else {
        dest.create(parent, name, entry.kind).map_err(cfb)?
    };
    if entry.kind == Kind::Stream {
        dest.resize(new, 0).map_err(cfb)?;
        dest.write(new, 0, &entry.data).map_err(cfb)?;
    }
    let target = dest.entry_mut(new).map_err(cfb)?;
    target.clsid = entry.clsid;
    target.created = entry.created;
    target.modified = entry.modified;
    target.state_bits = entry.state_bits;
    if entry.kind == Kind::Storage {
        for child in source.children(id).map_err(cfb)? {
            copy_entry(
                source,
                child,
                dest,
                new,
                source.entry(child).map_err(cfb)?.name.clone(),
                depth + 1,
                merge,
            )?;
        }
    }
    Ok(new)
}
impl OleStorage {
    fn element_is_open(&self, parent: Element, id: Id) -> bool {
        self.objects.values().any(|object| match &object.data {
            Data::Storage(element) | Data::Stream(element, _) => {
                element.root_serial == parent.root_serial
                    && element.id == id
                    && self.session(*element).is_ok()
            }
            _ => false,
        })
    }
    #[allow(clippy::too_many_arguments)]
    fn child(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        address: u64,
        parent: Element,
        name: Vec<u16>,
        kind: Kind,
        mode: u32,
        create: bool,
        out: u64,
    ) -> Hr<u32> {
        output(memory, out)?;
        check_mode(mode, create, false)?;
        if (can_read(mode) && !can_read(parent.mode))
            || (can_write(mode) && !can_write(parent.mode))
        {
            return Err(ACCESS_DENIED);
        }
        xenora_cfb::valid_name(&name)
            .then_some(())
            .ok_or(INVALID_NAME)?;
        let session = self.session(parent)?;
        let existing = session.current.find(parent.id, &name);
        let generation = session.generation;
        let serial = self.objects.get(&address).ok_or(REVERTED)?.serial;
        if create && existing.is_ok() && mode & CREATE == 0 {
            return Err(EXISTS);
        }
        if let Ok(id) = existing
            && self.element_is_open(parent, id)
        {
            return Err(ACCESS_DENIED);
        }
        let child = if create {
            // Allocate the guest object before changing persistent contents.
            let data = Element {
                root: parent.root,
                root_serial: parent.root_serial,
                id: 0,
                generation,
                parent: Some((address, serial)),
                mode,
            };
            let pointer = self.allocate(
                memory,
                if kind == Kind::Storage {
                    Data::Storage(data)
                } else {
                    Data::Stream(data, 0)
                },
            )?;
            let changed = self.change(state, memory, parent, |document| {
                if let Ok(id) = existing {
                    document.remove(id).map_err(cfb)?;
                }
                document.create(parent.id, name, kind).map_err(cfb)
            });
            let id = match changed {
                Ok(id) => id,
                Err(error) => {
                    self.release(memory, pointer)?;
                    return Err(error);
                }
            };
            let child = Element { id, ..data };
            self.objects.get_mut(&pointer).ok_or(REVERTED)?.data = if kind == Kind::Storage {
                Data::Storage(child)
            } else {
                Data::Stream(child, 0)
            };
            pointer
        } else {
            let id = existing.map_err(cfb)?;
            if session.current.entry(id).map_err(cfb)?.kind != kind {
                return Err(NOT_FOUND);
            }
            let child = Element {
                root: parent.root,
                root_serial: parent.root_serial,
                id,
                generation,
                parent: Some((address, serial)),
                mode,
            };
            self.allocate(
                memory,
                if kind == Kind::Storage {
                    Data::Storage(child)
                } else {
                    Data::Stream(child, 0)
                },
            )?
        };
        put64(memory, out, child)?;
        Ok(S_OK)
    }
    fn move_between_files(
        &mut self,
        state: &ServicesState,
        source: Element,
        id: Id,
        dest: Element,
        name: Vec<u16>,
    ) -> Hr<u32> {
        if !can_read(source.mode) || !can_write(source.mode) || !can_write(dest.mode) {
            return Err(ACCESS_DENIED);
        }
        let from = self.session(source)?;
        let to = self.session(dest)?;
        let direct_from = from.mode & TRANSACTED == 0;
        let direct_to = to.mode & TRANSACTED == 0;
        let mut source_doc = from.current.clone();
        let mut dest_doc = to.current.clone();
        copy_entry(&source_doc, id, &mut dest_doc, dest.id, name, 0, false)?;
        source_doc.remove(id).map_err(cfb)?;
        let from_bytes = source_doc.encode().map_err(cfb)?;
        let to_bytes = dest_doc.encode().map_err(cfb)?;
        if from_bytes.len() > MAX_IMAGE || to_bytes.len() > MAX_IMAGE {
            return Err(MEDIUM_FULL);
        }
        match (direct_from, direct_to, &from.backing, &to.backing) {
            (true, true, Backing::File(from), Backing::File(to)) => state
                .objects
                .lock()
                .expect("synthetic drive")
                .replace_cfb_pair((from, &from_bytes), (to, &to_bytes))?,
            (false, false, _, _) => (),
            _ => return Err(INVALID_FUNCTION),
        }
        let from = self.sessions.get_mut(&source.root).ok_or(REVERTED)?;
        if direct_from {
            from.committed = source_doc.clone();
        }
        from.current = source_doc;
        let to = self.sessions.get_mut(&dest.root).ok_or(REVERTED)?;
        if direct_to {
            to.committed = dest_doc.clone();
        }
        to.current = dest_doc;
        Ok(S_OK)
    }
    fn storage_method(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        address: u64,
        element: Element,
        slot: usize,
        a: &[u64; 7],
    ) -> Hr<u32> {
        match slot {
            0..=3 => {
                let (kind, create, mode, out) = match slot {
                    0 | 2 if a[2] as u32 == 0 && a[3] as u32 == 0 => (
                        if slot == 0 {
                            Kind::Stream
                        } else {
                            Kind::Storage
                        },
                        true,
                        a[1] as u32,
                        a[4],
                    ),
                    1 if a[1] == 0 && a[3] as u32 == 0 => (Kind::Stream, false, a[2] as u32, a[4]),
                    3 if a[1] == 0 && a[3] == 0 && a[4] as u32 == 0 => {
                        (Kind::Storage, false, a[2] as u32, a[5])
                    }
                    _ => return Err(INVALID_FLAG),
                };
                let name = read_name(memory, a[0], 31)?;
                self.child(
                    state, memory, address, element, name, kind, mode, create, out,
                )
            }
            4 => {
                if a[0] as u32 != 0 || a[1] != 0 || a[2] != 0 {
                    return Err(INVALID_FLAG);
                }
                let Data::Storage(dest) = self.data(a[3])? else {
                    return Err(INVALID_POINTER);
                };
                if !can_read(element.mode) {
                    return Err(ACCESS_DENIED);
                }
                let source = self.session(element)?.current.clone();
                if element.root == dest.root {
                    let mut current = Some(dest.id);
                    while let Some(id) = current {
                        if id == element.id {
                            return Err(INVALID_FUNCTION);
                        }
                        current = source.entry(id).map_err(cfb)?.parent;
                    }
                }
                self.change(state, memory, dest, |target| {
                    for id in source.children(element.id).map_err(cfb)? {
                        let name = source.entry(id).map_err(cfb)?.name.clone();
                        copy_entry(&source, id, target, dest.id, name, 0, true)?;
                    }
                    let orig = source.entry(element.id).map_err(cfb)?;
                    let copy = target.entry_mut(dest.id).map_err(cfb)?;
                    copy.clsid = orig.clsid;
                    copy.state_bits = orig.state_bits;
                    Ok(S_OK)
                })
            }
            5 => {
                let name = read_name(memory, a[0], 31)?;
                let new_name = read_name(memory, a[2], 31)?;
                let Data::Storage(dest) = self.data(a[1])? else {
                    return Err(INVALID_POINTER);
                };
                let id = self
                    .session(element)?
                    .current
                    .find(element.id, &name)
                    .map_err(cfb)?;
                if self.element_is_open(element, id) {
                    return Err(ACCESS_DENIED);
                }
                if element.root == dest.root {
                    let doc = &self.session(element)?.current;
                    if doc.find(dest.id, &new_name) == Ok(id) {
                        return Err(ACCESS_DENIED);
                    }
                    let mut current = Some(dest.id);
                    while let Some(parent) = current {
                        if parent == id {
                            return Err(ACCESS_DENIED);
                        }
                        current = doc.entry(parent).map_err(cfb)?.parent;
                    }
                }
                match a[3] as u32 {
                    0 if element.root == dest.root && can_write(element.mode) => {
                        self.change(state, memory, dest, |doc| {
                            doc.move_entry(id, dest.id, new_name)
                                .map(|()| S_OK)
                                .map_err(cfb)
                        })
                    }
                    0 if element.root != dest.root => {
                        self.move_between_files(state, element, id, dest, new_name)
                    }
                    1 if can_read(element.mode) => {
                        let source = self.session(element)?.current.clone();
                        self.change(state, memory, dest, |doc| {
                            copy_entry(&source, id, doc, dest.id, new_name, 0, false).map(|_| S_OK)
                        })
                    }
                    _ => Err(INVALID_FUNCTION),
                }
            }
            6 => self.commit(state, memory, element, a[0] as u32),
            7 => self.revert(element),
            8 => {
                if a[0] != 0 || a[1] != 0 || a[2] != 0 {
                    return Err(INVALID_FLAG);
                }
                if !can_read(element.mode) {
                    return Err(ACCESS_DENIED);
                }
                output(memory, a[3])?;
                let session = self.session(element)?;
                let entries = session
                    .current
                    .children(element.id)
                    .map_err(cfb)?
                    .into_iter()
                    .map(|id| {
                        session
                            .current
                            .entry(id)
                            .map(StatSnapshot::new)
                            .map_err(cfb)
                    })
                    .collect::<Hr<Vec<_>>>()?;
                let entries = Arc::from(entries);
                let serial = self.objects.get(&address).ok_or(REVERTED)?.serial;
                let element = Element {
                    parent: Some((address, serial)),
                    generation: session.generation,
                    ..element
                };
                let pointer = self.allocate(
                    memory,
                    Data::Enum {
                        element,
                        entries,
                        position: 0,
                    },
                )?;
                put64(memory, a[3], pointer)?;
                Ok(S_OK)
            }
            9 | 10 => {
                let name = read_name(memory, a[0], 31)?;
                let new_name = if slot == 10 {
                    Some(read_name(memory, a[1], 31)?)
                } else {
                    None
                };
                self.change(state, memory, element, |doc| {
                    let id = doc.find(element.id, &name).map_err(cfb)?;
                    if let Some(name) = new_name {
                        doc.rename(id, name).map_err(cfb)?;
                    } else {
                        doc.remove(id).map_err(cfb)?;
                    }
                    Ok(S_OK)
                })
            }
            11 => {
                let name = if a[0] == 0 {
                    None
                } else {
                    Some(read_name(memory, a[0], 31)?)
                };
                let created = time_value(memory, a[1])?;
                let accessed = time_value(memory, a[2])?;
                let modified = time_value(memory, a[3])?;
                if name.is_none()
                    && element.id == 0
                    && let Backing::File(path) = &self.session(element)?.backing
                {
                    if !can_write(element.mode) {
                        return Err(ACCESS_DENIED);
                    }
                    if self.session(element)?.mode & TRANSACTED != 0 {
                        let session = self.sessions.get_mut(&element.root).ok_or(REVERTED)?;
                        for (pending, value) in session
                            .pending_times
                            .iter_mut()
                            .zip([created, accessed, modified])
                        {
                            if value.is_some() {
                                *pending = value;
                            }
                        }
                    } else {
                        state
                            .objects
                            .lock()
                            .expect("synthetic drive")
                            .set_cfb_times(path, [created, accessed, modified])?;
                    }
                    return Ok(S_OK);
                }
                self.change(state, memory, element, |doc| {
                    let id = if let Some(name) = name {
                        doc.find(element.id, &name).map_err(cfb)?
                    } else {
                        element.id
                    };
                    let entry = doc.entry_mut(id).map_err(cfb)?;
                    if entry.kind == Kind::Stream {
                        return Ok(S_OK);
                    }
                    if id != 0
                        && let Some(created) = created
                    {
                        entry.created = created;
                    }
                    if let Some(modified) = modified {
                        entry.modified = modified;
                    }
                    Ok(S_OK)
                })
            }
            12 | 13 => {
                let clsid = if slot == 12 {
                    Some(read_guid(memory, a[0])?)
                } else {
                    None
                };
                self.change(state, memory, element, |doc| {
                    let entry = doc.entry_mut(element.id).map_err(cfb)?;
                    if let Some(clsid) = clsid {
                        entry.clsid = clsid;
                    } else {
                        let mask = a[1] as u32;
                        entry.state_bits = (entry.state_bits & !mask) | (a[0] as u32 & mask);
                    }
                    Ok(S_OK)
                })
            }
            14 => {
                let session = self.session(element)?;
                let mut entry = session.current.entry(element.id).map_err(cfb)?.clone();
                let mut accessed = 0;
                if element.id == 0
                    && let Backing::File(path) = &session.backing
                    && let Some(times) = state
                        .objects
                        .lock()
                        .expect("synthetic drive")
                        .cfb_times(path)
                {
                    entry.created = session.pending_times[0].unwrap_or(times[0]);
                    accessed = session.pending_times[1].unwrap_or(times[1]);
                    entry.modified = session.pending_times[2].unwrap_or(times[2]);
                }
                let name = if element.id == 0 {
                    match &session.backing {
                        Backing::File(path) => format!("C:\\{path}").encode_utf16().collect(),
                        Backing::Lock(_) => Vec::new(),
                    }
                } else {
                    entry.name.clone()
                };
                write_stat(
                    state,
                    memory,
                    Some(&entry),
                    &name,
                    element.mode,
                    0,
                    1,
                    a[0],
                    a[1] as u32,
                )?;
                memory
                    .write_u64(a[0] + 40, accessed)
                    .map_err(|_| INVALID_POINTER)?;
                Ok(S_OK)
            }
            _ => Err(INVALID_FUNCTION),
        }
    }
    fn stream_position(&mut self, address: u64, position: u64) -> Hr {
        let Data::Stream(_, cursor) = &mut self.objects.get_mut(&address).ok_or(REVERTED)?.data
        else {
            return Err(INVALID_POINTER);
        };
        *cursor = position;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn stream_method(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        address: u64,
        element: Element,
        position: u64,
        slot: usize,
        a: &[u64; 7],
    ) -> Hr<u32> {
        match slot {
            0 => {
                put32(memory, a[2], 0)?;
                if !can_read(element.mode) {
                    return Err(ACCESS_DENIED);
                }
                let data = &self
                    .session(element)?
                    .current
                    .entry(element.id)
                    .map_err(cfb)?
                    .data;
                let start = usize::try_from(position)
                    .unwrap_or(usize::MAX)
                    .min(data.len());
                let count = (a[1] as u32 as usize).min(data.len() - start);
                if count != 0 {
                    memory
                        .write_bytes(a[0], &data[start..start + count])
                        .map_err(|_| INVALID_POINTER)?;
                }
                put32(memory, a[2], count as u32)?;
                self.stream_position(address, position + count as u64)?;
                Ok(if count == a[1] as u32 as usize {
                    S_OK
                } else {
                    S_FALSE
                })
            }
            1 => {
                put32(memory, a[2], 0)?;
                if !can_write(element.mode) {
                    return Err(ACCESS_DENIED);
                }
                let bytes = read_bytes(memory, a[0], a[1] as u32 as usize)?;
                if !bytes.is_empty() {
                    let offset = usize::try_from(position).map_err(|_| MEDIUM_FULL)?;
                    self.change(state, memory, element, |doc| {
                        doc.write(element.id, offset, &bytes).map_err(cfb)
                    })?;
                    self.stream_position(address, position + bytes.len() as u64)?;
                }
                put32(memory, a[2], bytes.len() as u32)?;
                Ok(S_OK)
            }
            2 => {
                let base = match a[1] as u32 {
                    0 => 0,
                    1 => position,
                    2 => self
                        .session(element)?
                        .current
                        .entry(element.id)
                        .map_err(cfb)?
                        .data
                        .len() as u64,
                    _ => return Err(INVALID_FUNCTION),
                };
                let next = i128::from(base) + i128::from(a[0] as i64);
                let next = u64::try_from(next).map_err(|_| INVALID_FUNCTION)?;
                put64(memory, a[2], next)?;
                self.stream_position(address, next)?;
                Ok(S_OK)
            }
            3 => {
                let size = usize::try_from(a[0]).map_err(|_| MEDIUM_FULL)?;
                self.change(state, memory, element, |doc| {
                    doc.resize(element.id, size).map(|()| S_OK).map_err(cfb)
                })
            }
            4 => {
                put64(memory, a[2], 0)?;
                put64(memory, a[3], 0)?;
                if !can_read(element.mode) || a[0] == address {
                    return Err(INVALID_FUNCTION);
                }
                let Data::Stream(dest, dest_position) = self.data(a[0])? else {
                    return Err(INVALID_FUNCTION);
                };
                let source = &self
                    .session(element)?
                    .current
                    .entry(element.id)
                    .map_err(cfb)?
                    .data;
                let start = usize::try_from(position)
                    .unwrap_or(usize::MAX)
                    .min(source.len());
                let len = usize::try_from(a[1])
                    .unwrap_or(usize::MAX)
                    .min(source.len() - start);
                let bytes = source[start..start + len].to_vec();
                if len != 0 {
                    self.change(state, memory, dest, |doc| {
                        doc.write(
                            dest.id,
                            usize::try_from(dest_position).map_err(|_| MEDIUM_FULL)?,
                            &bytes,
                        )
                        .map_err(cfb)
                    })?;
                    self.stream_position(a[0], dest_position + len as u64)?;
                    self.stream_position(address, position + len as u64)?;
                }
                put64(memory, a[2], len as u64)?;
                put64(memory, a[3], len as u64)?;
                Ok(if len as u64 == a[1] { S_OK } else { S_FALSE })
            }
            5 => self.commit(state, memory, element, a[0] as u32),
            6 => self.revert(element),
            7 | 8 => Err(INVALID_FUNCTION),
            9 => {
                let entry = self
                    .session(element)?
                    .current
                    .entry(element.id)
                    .map_err(cfb)?;
                write_stat(
                    state,
                    memory,
                    Some(entry),
                    &entry.name,
                    element.mode,
                    entry.data.len() as u64,
                    2,
                    a[0],
                    a[1] as u32,
                )
            }
            10 => {
                output(memory, a[0])?;
                let pointer = self.allocate(memory, Data::Stream(element, position))?;
                put64(memory, a[0], pointer)?;
                Ok(S_OK)
            }
            _ => Err(INVALID_FUNCTION),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn lock_method(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        address: u64,
        base: u64,
        size: usize,
        slot: usize,
        a: &[u64; 7],
    ) -> Hr<u32> {
        match slot {
            0 => {
                put32(memory, a[3], 0)?;
                let start = usize::try_from(a[0]).unwrap_or(usize::MAX).min(size);
                let count = (a[2] as u32 as usize).min(size - start);
                if count != 0 {
                    let bytes = read_bytes(memory, base + start as u64, count)?;
                    memory
                        .write_bytes(a[1], &bytes)
                        .map_err(|_| INVALID_POINTER)?;
                }
                put32(memory, a[3], count as u32)?;
                Ok(S_OK)
            }
            1 | 3 => {
                if self
                    .sessions
                    .values()
                    .any(|session| session.backing == Backing::Lock(address))
                {
                    return Err(SHARE_VIOLATION);
                }
                let mut bytes = read_bytes(memory, base, size)?;
                if slot == 1 {
                    put32(memory, a[3], 0)?;
                    let data = read_bytes(memory, a[1], a[2] as u32 as usize)?;
                    if data.is_empty() {
                        return Ok(S_OK);
                    }
                    let start = usize::try_from(a[0]).map_err(|_| MEDIUM_FULL)?;
                    let end = start
                        .checked_add(data.len())
                        .filter(|end| *end <= MAX_IMAGE)
                        .ok_or(MEDIUM_FULL)?;
                    bytes.resize(bytes.len().max(end), 0);
                    bytes[start..end].copy_from_slice(&data);
                    self.replace_lock(memory, address, &bytes)?;
                    put32(memory, a[3], data.len() as u32)?;
                } else {
                    let len = usize::try_from(a[0])
                        .ok()
                        .filter(|n| *n <= MAX_IMAGE)
                        .ok_or(MEDIUM_FULL)?;
                    bytes.resize(len, 0);
                    self.replace_lock(memory, address, &bytes)?;
                }
                Ok(S_OK)
            }
            2 => Ok(S_OK),
            4 | 5 => Err(INVALID_FUNCTION),
            6 => write_stat(
                state,
                memory,
                None,
                &[],
                0,
                size as u64,
                3,
                a[0],
                a[1] as u32,
            ),
            _ => Err(INVALID_FUNCTION),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn enum_method(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        address: u64,
        element: Element,
        entries: Arc<[StatSnapshot]>,
        position: usize,
        slot: usize,
        a: &[u64; 7],
    ) -> Hr<u32> {
        let next = match slot {
            0 => {
                let requested = a[0] as u32 as usize;
                if a[2] == 0 && requested != 1 {
                    return Err(INVALID_POINTER);
                }
                put32(memory, a[2], 0)?;
                let count = requested.min(entries.len() - position);
                if count > 0 {
                    memory
                        .check_write(a[1], count * 80)
                        .map_err(|_| INVALID_POINTER)?;
                }
                let mut images = Vec::with_capacity(count * 80);
                let mut allocated = Vec::with_capacity(count);
                let result = (|| {
                    for snapshot in &entries[position..position + count] {
                        let entry = &snapshot.entry;
                        let ptr = alloc_name(state, memory, &entry.name)?;
                        allocated.push(ptr);
                        images.extend(stat_image(
                            Some(entry),
                            element.mode,
                            snapshot.size,
                            if entry.kind == Kind::Storage { 1 } else { 2 },
                            ptr,
                        ));
                    }
                    if count != 0 {
                        memory
                            .write_bytes(a[1], &images)
                            .map_err(|_| INVALID_POINTER)?;
                    }
                    put32(memory, a[2], count as u32)
                })();
                if let Err(error) = result {
                    if let Some(heap) = com::task_heap(state, memory) {
                        for ptr in allocated {
                            memory.release_heap_allocation(heap, ptr);
                        }
                    }
                    return Err(error);
                }
                position + count
            }
            1 => position
                .saturating_add(a[0] as u32 as usize)
                .min(entries.len()),
            2 => 0,
            3 => {
                output(memory, a[0])?;
                let pointer = self.allocate(
                    memory,
                    Data::Enum {
                        element,
                        entries,
                        position,
                    },
                )?;
                put64(memory, a[0], pointer)?;
                return Ok(S_OK);
            }
            _ => return Err(INVALID_FUNCTION),
        };
        let Data::Enum {
            position: cursor, ..
        } = &mut self.objects.get_mut(&address).ok_or(REVERTED)?.data
        else {
            return Err(INVALID_FUNCTION);
        };
        *cursor = next;
        Ok(if slot < 2 && next - position < a[0] as u32 as usize {
            S_FALSE
        } else {
            S_OK
        })
    }
    #[allow(clippy::too_many_arguments)]
    fn invoke(
        &mut self,
        state: &ServicesState,
        memory: &mut GuestMemory,
        address: u64,
        interface: Interface,
        slot: usize,
        a: &[u64; 7],
    ) -> Hr<u32> {
        if slot == 1 {
            if self.data(address).is_err() {
                return Ok(0);
            }
            return self.add_ref(address);
        }
        if slot == 2 {
            return Ok(self.release(memory, address).unwrap_or(0));
        }
        let out = match (interface, slot) {
            (_, 0) => Some(a[1]),
            (Interface::Storage, 3..=5) => Some(a[4]),
            (Interface::Storage, 6) => Some(a[5]),
            (Interface::Storage, 11) => Some(a[3]),
            (Interface::Stream, 13) | (Interface::Enum, 6) => Some(a[0]),
            _ => None,
        };
        if let Some(out) = out {
            output(memory, out)?;
        }
        if slot == 0 {
            let data = self.data(address)?;
            let requested = read_guid(memory, a[0])?;
            if requested != iid(0)
                && requested != iid(data.interface().iid())
                && !(data.interface() == Interface::Stream
                    && requested
                        == [
                            0x30, 0x3a, 0x73, 0x0c, 0x1c, 0x2a, 0xce, 0x11, 0xad, 0xe5, 0x00, 0xaa,
                            0x00, 0x44, 0x77, 0x3d,
                        ])
            {
                return Err(E_NOINTERFACE);
            }
            self.add_ref(address)?;
            put64(memory, a[1], address)?;
            return Ok(S_OK);
        }
        let data = self.data(address)?;
        if data.interface() != interface {
            return Err(INVALID_FUNCTION);
        }
        match data {
            Data::Storage(element) => {
                self.storage_method(state, memory, address, element, slot - 3, a)
            }
            Data::Stream(element, position) => {
                self.stream_method(state, memory, address, element, position, slot - 3, a)
            }
            Data::LockBytes { base, size, .. } => {
                self.lock_method(state, memory, address, base, size, slot - 3, a)
            }
            Data::Enum {
                element,
                entries,
                position,
            } => self.enum_method(
                state,
                memory,
                address,
                element,
                entries,
                position,
                slot - 3,
                a,
            ),
        }
    }
}

pub(crate) fn register_object_methods(registry: &mut ImportRegistry, state: &Arc<ServicesState>) {
    let mut vtables = BTreeMap::new();
    for interface in [
        Interface::Storage,
        Interface::Stream,
        Interface::Lock,
        Interface::Enum,
    ] {
        let mut slots = Vec::new();
        for (slot, (method, count)) in [("QueryInterface", 2), ("AddRef", 0), ("Release", 0)]
            .into_iter()
            .chain(interface.slots().iter().copied())
            .enumerate()
        {
            let name = format!("{}_{method}", interface.name());
            let captured = Arc::clone(state);
            registry.register_with_status(
                MODULE,
                &name,
                ServiceStatus::Partial,
                move |args, _, memory| {
                    let mut a = [0; 7];
                    for (index, value) in a[..count].iter_mut().enumerate() {
                        *value = args
                            .get(index + 1, memory)
                            .map_err(ExitReason::MemoryFault)?;
                    }
                    let hr = captured
                        .ole_storage
                        .lock()
                        .expect("structured storage")
                        .invoke(&captured, memory, args.rcx, interface, slot, &a);
                    Ok(u64::from(hr.unwrap_or_else(|error| error)))
                },
            );
            let index = registry
                .service_index(MODULE, &name)
                .expect("registered storage method");
            slots.push(registry.dynamic_trampolines().expose(index));
        }
        vtables.insert(interface, slots);
    }
    state
        .ole_storage
        .lock()
        .expect("structured storage")
        .vtables = vtables;
}

fn with_storage(
    context: &mut ServiceContext<'_>,
    action: impl FnOnce(&mut OleStorage, &ServicesState, &mut GuestMemory) -> Hr<u32>,
) -> Result<i32, ExitReason> {
    let mut storage = context
        .state
        .ole_storage
        .lock()
        .expect("structured storage");
    result(action(&mut storage, context.state, context.memory))
}
fn options(memory: &GuestMemory, address: u64, create: bool) -> Hr<Version> {
    if address == 0 {
        return Ok(Version::V3);
    }
    let mut bytes = [0; 8];
    memory
        .read_bytes(address, &mut bytes)
        .map_err(|_| INVALID_POINTER)?;
    let version = u16::from_le_bytes([bytes[0], bytes[1]]);
    let reserved = u16::from_le_bytes([bytes[2], bytes[3]]);
    let sector = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| INVALID_POINTER)?);
    if !matches!(version, 1 | 2) || reserved != 0 {
        return Err(INVALID_FLAG);
    }
    if version == 2
        && memory
            .read_u64(address.checked_add(8).ok_or(INVALID_POINTER)?)
            .map_err(|_| INVALID_POINTER)?
            != 0
    {
        return Err(INVALID_FLAG);
    }
    if !create {
        memory
            .check_write(address.checked_add(4).ok_or(INVALID_POINTER)?, 4)
            .map_err(|_| INVALID_POINTER)?;
        return Ok(Version::V3);
    }
    match sector {
        512 => Ok(Version::V3),
        4096 => Ok(Version::V4),
        _ => Err(INVALID_FLAG),
    }
}
#[allow(clippy::too_many_arguments)]
fn storage_ex(
    context: &mut ServiceContext<'_>,
    name: u64,
    mode: u32,
    format: u32,
    attributes: u32,
    opts: u64,
    security: u64,
    interface: u64,
    out: u64,
    create: bool,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        output(memory, out)?;
        if !matches!(format, 0 | 5) && !(format == 4 && !create) || attributes != 0 || security != 0
        {
            return Err(INVALID_FLAG);
        }
        if read_guid(memory, interface)? != iid(0x0b) {
            return Err(E_NOINTERFACE);
        }
        if opts != 0 && format != 5 {
            return Err(INVALID_FLAG);
        }
        let version = options(memory, opts, create)?;
        let hr = storage.open(
            state,
            memory,
            Backing::File(path(memory, name)?),
            mode,
            create,
            version,
            out,
        )?;
        if !create && opts != 0 {
            let root = memory.read_u64(out).map_err(|_| INVALID_POINTER)?;
            let version = storage.sessions.get(&root).ok_or(REVERTED)?.current.version;
            put32(
                memory,
                opts + 4,
                if version == Version::V3 { 512 } else { 4096 },
            )?;
        }
        Ok(hr)
    })
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn stg_create_storage_ex(
    context: &mut ServiceContext<'_>,
    name: u64,
    mode: u32,
    format: u32,
    attributes: u32,
    opts: u64,
    security: u64,
    interface: u64,
    out: u64,
) -> Result<i32, ExitReason> {
    storage_ex(
        context, name, mode, format, attributes, opts, security, interface, out, true,
    )
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn stg_open_storage_ex(
    context: &mut ServiceContext<'_>,
    name: u64,
    mode: u32,
    format: u32,
    attributes: u32,
    opts: u64,
    security: u64,
    interface: u64,
    out: u64,
) -> Result<i32, ExitReason> {
    storage_ex(
        context, name, mode, format, attributes, opts, security, interface, out, false,
    )
}
pub(crate) fn stg_create_docfile(
    context: &mut ServiceContext<'_>,
    name: u64,
    mode: u32,
    reserved: u32,
    out: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        output(memory, out)?;
        if reserved != 0 {
            return Err(INVALID_FLAG);
        }
        storage.open(
            state,
            memory,
            Backing::File(path(memory, name)?),
            mode,
            true,
            Version::V3,
            out,
        )
    })
}
pub(crate) fn stg_open_storage(
    context: &mut ServiceContext<'_>,
    name: u64,
    priority: u64,
    mode: u32,
    exclude: u64,
    reserved: u32,
    out: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        output(memory, out)?;
        if priority != 0 || exclude != 0 || reserved != 0 {
            return Err(INVALID_FLAG);
        }
        storage.open(
            state,
            memory,
            Backing::File(path(memory, name)?),
            mode,
            false,
            Version::V3,
            out,
        )
    })
}
pub(crate) fn stg_is_storage_file(
    context: &mut ServiceContext<'_>,
    name: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        let bytes = storage.backing_bytes(state, memory, &Backing::File(path(memory, name)?))?;
        Ok(if Document::decode(&bytes).is_ok() {
            S_OK
        } else {
            S_FALSE
        })
    })
}
pub(crate) fn stg_is_storage_ilock_bytes(
    context: &mut ServiceContext<'_>,
    lock: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        let bytes = storage.backing_bytes(state, memory, &Backing::Lock(lock))?;
        Ok(if Document::decode(&bytes).is_ok() {
            S_OK
        } else {
            S_FALSE
        })
    })
}
pub(crate) fn stg_create_docfile_on_ilock_bytes(
    context: &mut ServiceContext<'_>,
    lock: u64,
    mode: u32,
    reserved: u32,
    out: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        output(memory, out)?;
        if reserved != 0 {
            return Err(INVALID_FLAG);
        }
        if !matches!(storage.data(lock)?, Data::LockBytes { .. }) {
            return Err(INVALID_POINTER);
        }
        storage.open(
            state,
            memory,
            Backing::Lock(lock),
            mode,
            true,
            Version::V3,
            out,
        )
    })
}
pub(crate) fn stg_open_storage_on_ilock_bytes(
    context: &mut ServiceContext<'_>,
    lock: u64,
    priority: u64,
    mode: u32,
    exclude: u64,
    reserved: u32,
    out: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        output(memory, out)?;
        if priority != 0 || exclude != 0 || reserved != 0 {
            return Err(INVALID_FLAG);
        }
        if !matches!(storage.data(lock)?, Data::LockBytes { .. }) {
            return Err(INVALID_POINTER);
        }
        storage.open(
            state,
            memory,
            Backing::Lock(lock),
            mode,
            false,
            Version::V3,
            out,
        )
    })
}
pub(crate) fn create_ilock_bytes_on_hglobal(
    context: &mut ServiceContext<'_>,
    global: u64,
    delete: bool,
    out: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, _, memory| {
        output(memory, out)?;
        if global != 0
            && storage
                .objects
                .values()
                .any(|object| matches!(object.data,Data::LockBytes{base,..} if base==global))
        {
            return Err(SHARE_VIOLATION);
        }
        let (base, size) = if global == 0 {
            (
                memory
                    .map_heap_allocation(PROCESS_HEAP, 1)
                    .map_err(|_| E_OUTOFMEMORY)?,
                0,
            )
        } else {
            (
                global,
                memory
                    .heap_allocation_size(PROCESS_HEAP, global)
                    .filter(|size| *size <= MAX_IMAGE)
                    .ok_or(INVALID_POINTER)?,
            )
        };
        let pointer = match storage.allocate(memory, Data::LockBytes { base, size, delete }) {
            Ok(ptr) => ptr,
            Err(error) => {
                if global == 0 {
                    memory.release_heap_allocation(PROCESS_HEAP, base);
                }
                return Err(error);
            }
        };
        put64(memory, out, pointer)?;
        Ok(S_OK)
    })
}
pub(crate) fn get_hglobal_from_ilock_bytes(
    context: &mut ServiceContext<'_>,
    lock: u64,
    out: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, _, memory| {
        output(memory, out)?;
        let Data::LockBytes { base, .. } = storage.data(lock)? else {
            return Err(INVALID_POINTER);
        };
        put64(memory, out, base)?;
        Ok(S_OK)
    })
}
pub(crate) fn write_class_stg(
    context: &mut ServiceContext<'_>,
    object: u64,
    clsid: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        let Data::Storage(element) = storage.data(object)? else {
            return Err(INVALID_POINTER);
        };
        let guid = read_guid(memory, clsid)?;
        storage.change(state, memory, element, |doc| {
            doc.entry_mut(element.id).map_err(cfb)?.clsid = guid;
            Ok(S_OK)
        })
    })
}
pub(crate) fn read_class_stg(
    context: &mut ServiceContext<'_>,
    object: u64,
    clsid: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, _, memory| {
        let Data::Storage(element) = storage.data(object)? else {
            return Err(INVALID_POINTER);
        };
        if !can_read(element.mode) {
            return Err(ACCESS_DENIED);
        }
        let guid = storage
            .session(element)?
            .current
            .entry(element.id)
            .map_err(cfb)?
            .clsid;
        memory
            .write_bytes(clsid, &guid)
            .map_err(|_| INVALID_POINTER)?;
        Ok(S_OK)
    })
}
// MS-OLEDS CompObjStream, bounded ANSI user type and numeric predefined clipboard format.
fn compobj_name() -> Vec<u16> {
    "\u{1}CompObj".encode_utf16().collect()
}
fn compobj_bytes(format: u32, user_type: &[u16]) -> Hr<Vec<u8>> {
    if format >= 0xc000 || user_type.iter().any(|unit| *unit > 0x7f) {
        return Err(INVALID_FUNCTION);
    }
    let mut bytes = vec![0; 28];
    bytes[..4].copy_from_slice(&0x0000_fffe_u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x0000_0a03_u32.to_le_bytes());
    bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&(user_type.len() as u32 + 1).to_le_bytes());
    bytes.extend(user_type.iter().map(|unit| *unit as u8));
    bytes.push(0);
    if format == 0 {
        bytes.extend_from_slice(&0u32.to_le_bytes());
    } else {
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(&format.to_le_bytes());
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    Ok(bytes)
}
fn read_compobj(bytes: &[u8]) -> Hr<(u32, Vec<u16>)> {
    fn dword(bytes: &[u8], offset: usize) -> Hr<u32> {
        Ok(u32::from_le_bytes(
            bytes
                .get(offset..offset + 4)
                .ok_or(INVALID_HEADER)?
                .try_into()
                .map_err(|_| INVALID_HEADER)?,
        ))
    }
    let len = dword(bytes, 28)? as usize;
    if len > 1025 {
        return Err(INVALID_HEADER);
    }
    let text = bytes.get(32..32 + len).ok_or(INVALID_HEADER)?;
    if len != 0
        && (text.last() != Some(&0) || text[..len - 1].iter().any(|byte| *byte == 0 || *byte > 127))
    {
        return Err(INVALID_HEADER);
    }
    let name = text
        .iter()
        .take(len.saturating_sub(1))
        .map(|byte| u16::from(*byte))
        .collect();
    let format = match dword(bytes, 32 + len)? {
        0 => 0,
        u32::MAX => dword(bytes, 36 + len)?,
        _ => return Err(INVALID_FUNCTION),
    };
    if format >= 0xc000 {
        return Err(INVALID_FUNCTION);
    }
    Ok((format, name))
}
pub(crate) fn write_fmt_user_type_stg(
    context: &mut ServiceContext<'_>,
    object: u64,
    format: u32,
    user_type: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        let Data::Storage(element) = storage.data(object)? else {
            return Err(INVALID_POINTER);
        };
        if user_type == 0 {
            return Err(E_INVALIDARG);
        }
        let text = read_name(memory, user_type, 1024)?;
        let bytes = compobj_bytes(u32::from(format as u16), &text)?;
        storage.change(state, memory, element, |doc| {
            let name = compobj_name();
            let id = match doc.find(element.id, &name) {
                Ok(id) => id,
                Err(Error::NotFound) => doc.create(element.id, name, Kind::Stream).map_err(cfb)?,
                Err(e) => return Err(cfb(e)),
            };
            doc.resize(id, 0).map_err(cfb)?;
            doc.write(id, 0, &bytes).map_err(cfb)?;
            Ok(S_OK)
        })
    })
}
pub(crate) fn read_fmt_user_type_stg(
    context: &mut ServiceContext<'_>,
    object: u64,
    format: u64,
    user_type: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |storage, state, memory| {
        if format == 0 || user_type == 0 {
            return Err(E_POINTER);
        }
        memory.write_u16(format, 0).map_err(|_| INVALID_POINTER)?;
        output(memory, user_type)?;
        let Data::Storage(element) = storage.data(object)? else {
            return Err(INVALID_POINTER);
        };
        if !can_read(element.mode) {
            return Err(ACCESS_DENIED);
        }
        let doc = &storage.session(element)?.current;
        let id = doc.find(element.id, &compobj_name()).map_err(cfb)?;
        let (format_value, name) = read_compobj(&doc.entry(id).map_err(cfb)?.data)?;
        let pointer = alloc_name(state, memory, &name)?;
        memory
            .write_u16(format, format_value as u16)
            .map_err(|_| INVALID_POINTER)?;
        put64(memory, user_type, pointer)?;
        Ok(S_OK)
    })
}
pub(crate) fn stg_set_times(
    context: &mut ServiceContext<'_>,
    file: u64,
    created: u64,
    accessed: u64,
    modified: u64,
) -> Result<i32, ExitReason> {
    with_storage(context, |_, state, memory| {
        let path = path(memory, file)?;
        let times = [
            time_value(memory, created)?,
            time_value(memory, accessed)?,
            time_value(memory, modified)?,
        ];
        state
            .objects
            .lock()
            .expect("synthetic drive")
            .set_cfb_times(&path, times)?;
        Ok(S_OK)
    })
}

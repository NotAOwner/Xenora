// SPDX-License-Identifier: GPL-3.0-or-later

//! Binary Compound File implementation based on MS-CFB sections 2.2–2.6.

use crate::{
    Document, Entry, Error, Id, Kind, MAX_BYTES, MAX_ENTRIES, RbNode, Version, build_rb, check_rb,
    cmp_name, valid_name,
};
use std::collections::{BTreeMap, BTreeSet};

const FREE: u32 = 0xffff_ffff;
const END: u32 = 0xffff_fffe;
const FAT: u32 = 0xffff_fffd;
const DIF: u32 = 0xffff_fffc;
const MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const MINI: usize = 64;
const CUTOFF: usize = 4096;
// Bound the image independently of the logical stream payload. Allocation
// tables, directory entries and sector padding consume space as well.
const MAX_IMAGE: usize = MAX_BYTES + MAX_BYTES / 2;

fn invalid<T>() -> Result<T, Error> {
    Err(Error::InvalidHeader)
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("fixed-width field"),
    )
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(
        bytes[offset..offset + 8]
            .try_into()
            .expect("fixed-width field"),
    )
}

fn put16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn words(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
}

fn sector_size(version: Version) -> usize {
    match version {
        Version::V3 => 512,
        Version::V4 => 4096,
    }
}

fn sector(bytes: &[u8], width: usize, id: u32) -> Result<&[u8], Error> {
    let offset = (id as usize + 1)
        .checked_mul(width)
        .ok_or(Error::InvalidHeader)?;
    bytes
        .get(offset..offset.checked_add(width).ok_or(Error::InvalidHeader)?)
        .ok_or(Error::InvalidHeader)
}

fn claim(owned: &mut [bool], id: u32) -> Result<usize, Error> {
    let slot = owned.get_mut(id as usize).ok_or(Error::InvalidHeader)?;
    if std::mem::replace(slot, true) {
        return invalid();
    }
    Ok(id as usize)
}

// Every allocation chain has one owner, including FAT and DIFAT metadata.
// Marking sectors while walking rejects both cycles and overlapping streams.
fn chain(
    table: &[u32],
    owned: &mut [bool],
    start: u32,
    expected: Option<usize>,
    limit: usize,
) -> Result<Vec<u32>, Error> {
    let mut ids = Vec::new();
    let mut next = start;
    let ceiling = expected.unwrap_or(limit);
    while next != END {
        if ids.len() >= ceiling {
            return invalid();
        }
        let index = claim(owned, next)?;
        ids.push(next);
        next = *table.get(index).ok_or(Error::InvalidHeader)?;
    }
    if expected.is_some_and(|count| count != ids.len()) {
        return invalid();
    }
    Ok(ids)
}

fn collect(bytes: &[u8], width: usize, ids: &[u32]) -> Result<Vec<u8>, Error> {
    let mut result = Vec::with_capacity(ids.len() * width);
    for &id in ids {
        result.extend_from_slice(sector(bytes, width, id)?);
    }
    Ok(result)
}

fn optional(id: u32) -> Option<Id> {
    (id != FREE).then_some(id)
}

struct Record {
    entry: Entry,
    node: RbNode,
    child: Option<Id>,
    start: u32,
    size: usize,
}

fn read_record(bytes: &[u8], id: Id, version: Version) -> Result<Option<Record>, Error> {
    let ty = bytes[66];
    if ty == 0 {
        if id == 0
            || bytes[..68].iter().any(|byte| *byte != 0)
            || bytes[68..80].iter().any(|byte| *byte != 0xff)
            || bytes[80..].iter().any(|byte| *byte != 0)
        {
            return invalid();
        }
        return Ok(None);
    }
    let kind = match (id, ty) {
        (0, 5) | (1.., 1) => Kind::Storage,
        (1.., 2) => Kind::Stream,
        _ => return invalid(),
    };
    let name_size = u16_at(bytes, 64) as usize;
    if !(2..=64).contains(&name_size)
        || !name_size.is_multiple_of(2)
        || u16_at(bytes, name_size - 2) != 0
    {
        return invalid();
    }
    let name: Vec<u16> = bytes[..name_size - 2]
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    if !valid_name(&name) || (id == 0 && name != "Root Entry".encode_utf16().collect::<Vec<_>>()) {
        return invalid();
    }
    let node = RbNode {
        left: optional(u32_at(bytes, 68)),
        right: optional(u32_at(bytes, 72)),
        red: match bytes[67] {
            0 => true,
            1 => false,
            _ => return invalid(),
        },
    };
    let child = optional(u32_at(bytes, 76));
    if (id == 0 && (node.left.is_some() || node.right.is_some()))
        || (kind == Kind::Stream && child.is_some())
    {
        return invalid();
    }
    // Version 3 readers must ignore the high DWORD, which older writers did
    // not necessarily initialize (MS-CFB 2.6.3).
    let size = match version {
        Version::V3 => u64::from(u32_at(bytes, 120)),
        Version::V4 => u64_at(bytes, 120),
    };
    if size > MAX_BYTES as u64 {
        return Err(Error::Limit);
    }
    if id != 0 && kind == Kind::Storage && (size != 0 || u32_at(bytes, 116) != 0) {
        return invalid();
    }
    if id == 0 && u64_at(bytes, 100) != 0 {
        return invalid();
    }
    if kind == Kind::Stream
        && (bytes[80..96].iter().any(|byte| *byte != 0)
            || bytes[100..116].iter().any(|byte| *byte != 0))
    {
        return invalid();
    }
    let entry = Entry {
        name,
        kind,
        parent: None,
        clsid: bytes[80..96].try_into().expect("CLSID field"),
        state_bits: u32_at(bytes, 96),
        created: u64_at(bytes, 100),
        modified: u64_at(bytes, 108),
        data: Vec::new(),
    };
    Ok(Some(Record {
        entry,
        node,
        child,
        start: u32_at(bytes, 116),
        size: size as usize,
    }))
}

pub fn decode(bytes: &[u8]) -> Result<Document, Error> {
    if bytes.len() > MAX_IMAGE {
        return Err(Error::Limit);
    }
    if bytes.len() < 512
        || bytes[..8] != MAGIC
        || bytes[8..24].iter().any(|&b| b != 0)
        || u16_at(bytes, 24) != 0x3e
        || u16_at(bytes, 28) != 0xfffe
        || u16_at(bytes, 32) != 6
        || bytes[34..40].iter().any(|&b| b != 0)
        || u32_at(bytes, 56) != CUTOFF as u32
    {
        return invalid();
    }
    let version = match (u16_at(bytes, 26), u16_at(bytes, 30)) {
        (3, 9) => Version::V3,
        (4, 12) => Version::V4,
        _ => return invalid(),
    };
    let width = sector_size(version);
    if bytes.len() < width * 3
        || !bytes.len().is_multiple_of(width)
        || bytes[512..width].iter().any(|&b| b != 0)
    {
        return invalid();
    }
    let num = bytes.len() / width - 1;
    let fat_count = u32_at(bytes, 44) as usize;
    let dif_count = u32_at(bytes, 72) as usize;
    let per_fat = width / 4;
    if fat_count == 0
        || fat_count > num
        || fat_count * per_fat < num
        || dif_count > num
        || dif_count != fat_count.saturating_sub(109).div_ceil(per_fat - 1)
    {
        return invalid();
    }
    let mut owned = vec![false; num];
    let mut fat_ids = Vec::new();
    let mut dif_ids = Vec::new();
    let mut next = u32_at(bytes, 68);
    let mut locations: Vec<u32> = words(&bytes[76..512]).collect();
    for _ in 0..dif_count {
        claim(&mut owned, next)?;
        dif_ids.push(next);
        let data = sector(bytes, width, next)?;
        locations.extend(words(&data[..width - 4]));
        next = u32_at(data, width - 4);
    }
    if next != END
        || locations.len() < fat_count
        || locations[fat_count..].iter().any(|&v| v != FREE)
    {
        return invalid();
    }
    let mut fat = Vec::with_capacity(fat_count * per_fat);
    for &id in &locations[..fat_count] {
        claim(&mut owned, id)?;
        fat_ids.push(id);
        fat.extend(words(sector(bytes, width, id)?));
    }
    if fat[num..].iter().any(|&v| v != FREE)
        || fat_ids.iter().any(|&id| fat[id as usize] != FAT)
        || dif_ids.iter().any(|&id| fat[id as usize] != DIF)
    {
        return invalid();
    }
    let dir_count = u32_at(bytes, 40) as usize;
    let dir_limit = MAX_ENTRIES.div_ceil(width / 128);
    let expected_dirs = match version {
        Version::V3 if dir_count == 0 => None,
        Version::V4 if (1..=dir_limit).contains(&dir_count) => Some(dir_count),
        _ => return invalid(),
    };
    let dirs = chain(
        &fat,
        &mut owned,
        u32_at(bytes, 48),
        expected_dirs,
        dir_limit,
    )?;
    if dirs.is_empty() {
        return invalid();
    }
    let directory = collect(bytes, width, &dirs)?;
    let mut records = BTreeMap::new();
    for (id, data) in directory.as_chunks::<128>().0.iter().enumerate() {
        if let Some(record) = read_record(data, id as Id, version)? {
            records.insert(id as Id, record);
        }
    }
    // Assign parents only after walking the root containment hierarchy. A
    // global visited set detects cross-storage aliases and hierarchy cycles.
    let mut seen = BTreeSet::from([0]);
    let mut pending = vec![0];
    while let Some(parent) = pending.pop() {
        let root = records.get(&parent).ok_or(Error::InvalidTree)?.child;
        let mut stack = Vec::from_iter(root);
        let mut nodes = BTreeMap::new();
        let mut names = BTreeMap::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                return Err(Error::InvalidTree);
            }
            let record = records.get_mut(&id).ok_or(Error::InvalidTree)?;
            record.entry.parent = Some(parent);
            stack.extend(record.node.left);
            stack.extend(record.node.right);
            nodes.insert(
                id,
                RbNode {
                    left: record.node.left,
                    right: record.node.right,
                    red: record.node.red,
                },
            );
            names.insert(id, record.entry.name.clone());
            if record.entry.kind == Kind::Storage {
                pending.push(id);
            }
        }
        check_rb(root, &nodes, &names)?;
    }
    if seen.len() != records.len() {
        return Err(Error::InvalidTree);
    }

    let mini_count = u32_at(bytes, 64) as usize;
    // Each nonempty mini stream uses at most 64 mini sectors per directory entry.
    let max_mini = MAX_ENTRIES * (CUTOFF / MINI);
    if mini_count > max_mini.div_ceil(per_fat) {
        return invalid();
    }
    let mini_fat_ids = chain(&fat, &mut owned, u32_at(bytes, 60), Some(mini_count), num)?;
    let mut mini_fat = Vec::new();
    for id in mini_fat_ids {
        mini_fat.extend(words(sector(bytes, width, id)?));
    }
    let root = records.get(&0).ok_or(Error::InvalidTree)?;
    if !root.size.is_multiple_of(MINI)
        || root.size / MINI > max_mini
        || root.size / MINI > mini_fat.len()
    {
        return invalid();
    }
    let root_ids = chain(
        &fat,
        &mut owned,
        root.start,
        Some(root.size.div_ceil(width)),
        num,
    )?;
    let mut mini_stream = collect(bytes, width, &root_ids)?;
    mini_stream.truncate(root.size);
    let mut mini_owned = vec![false; mini_stream.len() / MINI];
    let mut total = 0usize;
    for record in records.values_mut() {
        if record.entry.kind != Kind::Stream {
            continue;
        }
        total = total.checked_add(record.size).ok_or(Error::Limit)?;
        if total > MAX_BYTES {
            return Err(Error::Limit);
        }
        let mut data = if record.size < CUTOFF {
            let ids = chain(
                &mini_fat,
                &mut mini_owned,
                record.start,
                Some(record.size.div_ceil(MINI)),
                max_mini,
            )?;
            let mut data = Vec::with_capacity(ids.len() * MINI);
            for id in ids {
                let offset = id as usize * MINI;
                data.extend_from_slice(&mini_stream[offset..offset + MINI]);
            }
            data
        } else {
            let ids = chain(
                &fat,
                &mut owned,
                record.start,
                Some(record.size.div_ceil(width)),
                num,
            )?;
            collect(bytes, width, &ids)?
        };
        data.truncate(record.size);
        record.entry.data = data;
    }
    if fat[..num]
        .iter()
        .zip(&owned)
        .any(|(&value, &used)| !used && value != FREE)
        || mini_fat.iter().enumerate().any(|(index, &value)| {
            !mini_owned.get(index).copied().unwrap_or(false) && value != FREE
        })
    {
        return invalid();
    }
    Document::from_entries(
        version,
        records
            .into_iter()
            .map(|(id, record)| (id, record.entry))
            .collect(),
    )
}

// The writer compacts allocation on every serialization. This makes resizing
// and deleting streams release all obsolete sectors, including mini sectors.
struct Allocator {
    width: usize,
    bytes: Vec<u8>,
    fat: Vec<u32>,
}

impl Allocator {
    fn new(width: usize) -> Self {
        Self {
            width,
            bytes: vec![0; width],
            fat: Vec::new(),
        }
    }

    fn stream(&mut self, data: &[u8]) -> u32 {
        if data.is_empty() {
            return END;
        }
        let first = self.fat.len() as u32;
        let count = data.len().div_ceil(self.width);
        self.bytes.extend_from_slice(data);
        self.bytes
            .resize(self.bytes.len().div_ceil(self.width) * self.width, 0);
        for index in 0..count {
            self.fat.push(if index + 1 == count {
                END
            } else {
                first + index as u32 + 1
            });
        }
        first
    }

    fn special(&mut self, kind: u32) -> u32 {
        let id = self.fat.len() as u32;
        self.fat.push(kind);
        self.bytes.resize(self.bytes.len() + self.width, 0xff);
        id
    }

    fn sector_mut(&mut self, id: u32) -> &mut [u8] {
        let offset = (id as usize + 1) * self.width;
        &mut self.bytes[offset..offset + self.width]
    }
}

pub fn encode(document: &Document) -> Result<Vec<u8>, Error> {
    document.validate()?;
    let width = sector_size(document.version);
    let per_fat = width / 4;
    let mut allocator = Allocator::new(width);
    let mut mini_stream = Vec::new();
    let mut mini_fat = Vec::new();
    let mut starts = BTreeMap::new();
    let mut nodes = BTreeMap::new();
    let mut children = BTreeMap::new();
    let ids: BTreeMap<Id, Id> = document
        .entries
        .keys()
        .copied()
        .enumerate()
        .map(|(index, id)| (id, index as Id))
        .collect();
    for (&id, entry) in &document.entries {
        match entry.kind {
            Kind::Storage => {
                let mut members: Vec<_> = document
                    .entries
                    .iter()
                    .filter(|(_, candidate)| candidate.parent == Some(id))
                    .map(|(&id, _)| id)
                    .collect();
                members
                    .sort_by(|a, b| cmp_name(&document.entries[a].name, &document.entries[b].name));
                let (root, tree) = build_rb(&members);
                nodes.extend(tree);
                children.insert(id, root);
            }
            Kind::Stream if entry.data.is_empty() => {
                starts.insert(id, END);
            }
            Kind::Stream if entry.data.len() < CUTOFF => {
                let start = mini_fat.len() as u32;
                let count = entry.data.len().div_ceil(MINI);
                for index in 0..count {
                    mini_fat.push(if index + 1 == count {
                        END
                    } else {
                        start + index as u32 + 1
                    });
                }
                mini_stream.extend_from_slice(&entry.data);
                mini_stream.resize(mini_stream.len().div_ceil(MINI) * MINI, 0);
                starts.insert(id, start);
            }
            Kind::Stream => {
                starts.insert(id, allocator.stream(&entry.data));
            }
        }
    }
    let mini_start = allocator.stream(&mini_stream);
    let mini_count = mini_fat.len().div_ceil(per_fat);
    let mini_fat_start = if mini_count == 0 {
        END
    } else {
        mini_fat.resize(mini_count * per_fat, FREE);
        let bytes: Vec<u8> = mini_fat.into_iter().flat_map(u32::to_le_bytes).collect();
        allocator.stream(&bytes)
    };
    let dir_count = document.entries.len().div_ceil(width / 128);
    let mut directory = vec![0u8; dir_count * width];
    for record in directory.as_chunks_mut::<128>().0 {
        for offset in [68, 72, 76] {
            put32(record, offset, FREE);
        }
    }
    let remap = |id: Option<Id>| id.map_or(FREE, |id| ids[&id]);
    for (&id, entry) in &document.entries {
        let offset = ids[&id] as usize * 128;
        let record = &mut directory[offset..offset + 128];
        for (index, &unit) in entry.name.iter().enumerate() {
            put16(record, index * 2, unit);
        }
        put16(record, 64, ((entry.name.len() + 1) * 2) as u16);
        record[66] = match (id, entry.kind) {
            (0, _) => 5,
            (_, Kind::Storage) => 1,
            (_, Kind::Stream) => 2,
        };
        let node = nodes.get(&id);
        record[67] = u8::from(!node.is_some_and(|node| node.red));
        put32(record, 68, remap(node.and_then(|node| node.left)));
        put32(record, 72, remap(node.and_then(|node| node.right)));
        put32(record, 76, remap(children.get(&id).copied().flatten()));
        record[80..96].copy_from_slice(&entry.clsid);
        put32(record, 96, entry.state_bits);
        put64(record, 100, if id == 0 { 0 } else { entry.created });
        put64(record, 108, entry.modified);
        let (start, size) = match (id, entry.kind) {
            (0, _) => (mini_start, mini_stream.len()),
            (_, Kind::Storage) => (0, 0),
            (_, Kind::Stream) => (starts[&id], entry.data.len()),
        };
        put32(record, 116, start);
        put64(record, 120, size as u64);
    }
    let directory_start = allocator.stream(&directory);
    let data_count = allocator.fat.len();
    let mut fat_count = 0;
    let mut dif_count = 0;
    loop {
        let next_fat = (data_count + fat_count + dif_count).div_ceil(per_fat);
        let next_dif = next_fat.saturating_sub(109).div_ceil(per_fat - 1);
        if (next_fat, next_dif) == (fat_count, dif_count) {
            break;
        }
        fat_count = next_fat;
        dif_count = next_dif;
    }
    if (data_count + fat_count + dif_count + 1) * width > MAX_IMAGE {
        return Err(Error::Limit);
    }
    let fat_ids: Vec<_> = (0..fat_count).map(|_| allocator.special(FAT)).collect();
    let dif_ids: Vec<_> = (0..dif_count).map(|_| allocator.special(DIF)).collect();
    allocator.fat.resize(fat_count * per_fat, FREE);
    for (index, &id) in fat_ids.iter().enumerate() {
        let words = allocator.fat[index * per_fat..(index + 1) * per_fat].to_vec();
        for (offset, value) in words.into_iter().enumerate() {
            put32(allocator.sector_mut(id), offset * 4, value);
        }
    }
    for (index, &id) in dif_ids.iter().enumerate() {
        let start = 109 + index * (per_fat - 1);
        let end = fat_count.min(start + per_fat - 1);
        let sector = allocator.sector_mut(id);
        for (offset, &fat_id) in fat_ids[start..end].iter().enumerate() {
            put32(sector, offset * 4, fat_id);
        }
        put32(
            sector,
            width - 4,
            dif_ids.get(index + 1).copied().unwrap_or(END),
        );
    }
    let header = &mut allocator.bytes[..width];
    header[..8].copy_from_slice(&MAGIC);
    put16(header, 24, 0x3e);
    put16(header, 26, if width == 512 { 3 } else { 4 });
    put16(header, 28, 0xfffe);
    put16(header, 30, width.trailing_zeros() as u16);
    put16(header, 32, 6);
    put32(header, 40, if width == 512 { 0 } else { dir_count as u32 });
    put32(header, 44, fat_count as u32);
    put32(header, 48, directory_start);
    put32(header, 56, CUTOFF as u32);
    put32(header, 60, mini_fat_start);
    put32(header, 64, mini_count as u32);
    put32(header, 68, dif_ids.first().copied().unwrap_or(END));
    put32(header, 72, dif_count as u32);
    for index in 0..109 {
        put32(
            header,
            76 + index * 4,
            fat_ids.get(index).copied().unwrap_or(FREE),
        );
    }
    Ok(allocator.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_versions_and_multiple_difat_sectors() {
        for version in [Version::V3, Version::V4] {
            let mut document = Document::new(version);
            let storage = document
                .create(0, "Nested".encode_utf16().collect(), Kind::Storage)
                .unwrap();
            for (index, size) in [0, 1, 64, 65, 4095, 4096, 4097, 18 * 1024 * 1024]
                .into_iter()
                .enumerate()
            {
                let id = document
                    .create(
                        storage,
                        format!("Stream{index}").encode_utf16().collect(),
                        Kind::Stream,
                    )
                    .unwrap();
                document.entries.get_mut(&id).unwrap().data = vec![index as u8; size];
            }
            let image = encode(&document).unwrap();
            if version == Version::V3 {
                assert!(u32_at(&image, 72) > 1);
            }
            let restored = decode(&image).unwrap();
            assert_eq!(restored.entries, document.entries);
            assert_eq!(encode(&restored).unwrap(), image);
        }
    }

    #[test]
    fn rejects_truncated_and_overlapping_chains() {
        let mut document = Document::new(Version::V3);
        let id = document
            .create(0, "Large".encode_utf16().collect(), Kind::Stream)
            .unwrap();
        document.entries.get_mut(&id).unwrap().data = vec![0x5a; 4096];
        let image = encode(&document).unwrap();
        for length in [0, 1, 511, 512, image.len() - 1] {
            assert!(decode(&image[..length]).is_err());
        }
        let fat_id = u32_at(&image, 76) as usize;
        let mut corrupt = image.clone();
        put32(&mut corrupt, (fat_id + 1) * 512, 0);
        assert!(decode(&corrupt).is_err());
        let mut corrupt = image.clone();
        let dir_id = u32_at(&image, 48) as usize;
        put32(&mut corrupt, (dir_id + 1) * 512 + 128 + 68, 1);
        assert!(decode(&corrupt).is_err());
    }

    #[test]
    fn rejects_cycles_in_difat_and_minifat_and_v4_oversized_length() {
        let mut doc = Document::new(Version::V3);
        let id = doc
            .create(0, "Large".encode_utf16().collect(), Kind::Stream)
            .unwrap();
        doc.resize(id, 16 * 1024 * 1024).unwrap();
        let mut image = doc.encode().unwrap();
        let dif = u32_at(&image, 68);
        assert!(u32_at(&image, 72) >= 2);
        put32(&mut image, (dif as usize + 1) * 512 + 508, dif);
        assert!(decode(&image).is_err());

        let mut doc = Document::new(Version::V4);
        let small = doc
            .create(0, "Small".encode_utf16().collect(), Kind::Stream)
            .unwrap();
        doc.resize(small, 65).unwrap();
        let image = doc.encode().unwrap();
        let mut invalid = image.clone();
        let minifat = u32_at(&invalid, 60) as usize;
        put32(&mut invalid, (minifat + 1) * 4096, 0);
        assert!(decode(&invalid).is_err());
        let mut invalid = image;
        let directory = u32_at(&invalid, 48) as usize;
        put64(&mut invalid, (directory + 1) * 4096 + 128 + 120, 1u64 << 40);
        assert!(decode(&invalid).is_err());
    }
}

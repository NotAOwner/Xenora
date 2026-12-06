// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded hierarchical storage model for Microsoft Compound File Binary Format.
#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub mod codec;

pub type Id = u32;
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Version {
    V3,
    V4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Storage,
    Stream,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidHeader,
    InvalidName,
    NotFound,
    Exists,
    InvalidKind,
    Limit,
    InvalidTree,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidHeader => "invalid compound file header or allocation data",
            Self::InvalidName => "invalid directory entry name",
            Self::NotFound => "directory entry not found",
            Self::Exists => "directory entry already exists",
            Self::InvalidKind => "invalid directory entry type",
            Self::Limit => "compound file implementation limit exceeded",
            Self::InvalidTree => "invalid compound file directory tree",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub name: Vec<u16>,
    pub parent: Option<Id>,
    pub kind: Kind,
    pub clsid: [u8; 16],
    pub created: u64,
    pub modified: u64,
    pub state_bits: u32,
    pub data: Vec<u8>,
}

impl Entry {
    fn new(name: Vec<u16>, parent: Option<Id>, kind: Kind) -> Self {
        Self {
            name,
            parent,
            kind,
            clsid: [0; 16],
            created: 0,
            modified: 0,
            state_bits: 0,
            data: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Document {
    pub version: Version,
    pub entries: BTreeMap<Id, Entry>,
    next_id: Id,
}

fn root_name() -> Vec<u16> {
    "Root Entry".encode_utf16().collect()
}

/// Directory names are measured in UTF-16 units excluding the terminating null.
pub fn valid_name(name: &[u16]) -> bool {
    !name.is_empty()
        && name.len() <= 31
        && name
            .iter()
            .all(|unit| !matches!(*unit, 0 | 0x2f | 0x5c | 0x3a | 0x21))
        && char::decode_utf16(name.iter().copied()).all(|value| value.is_ok())
}

/// [MS-CFB] section 2.6.4 compares individual UTF-16 units after simple
/// uppercase conversion. Surrogate units retain their binary values.
fn uppercase_unit(unit: u16) -> u16 {
    // Greek characters with iota subscript have one-to-one simple uppercase
    // mappings but expanded full uppercase mappings (Unicode Default Case
    // Algorithms, simple case conversion variant).
    match unit {
        0x1f80..=0x1f87 | 0x1f90..=0x1f97 | 0x1fa0..=0x1fa7 => return unit + 8,
        0x1fb3 | 0x1fc3 | 0x1ff3 => return unit + 9,
        _ => {}
    }
    let Some(character) = char::from_u32(u32::from(unit)) else {
        return unit;
    };
    let mut uppercase = character.to_uppercase();
    match (uppercase.next(), uppercase.next()) {
        (Some(single), None) => u16::try_from(u32::from(single)).unwrap_or(unit),
        _ => unit,
    }
}

pub fn cmp_name(a: &[u16], b: &[u16]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| {
        a.iter()
            .copied()
            .map(uppercase_unit)
            .cmp(b.iter().copied().map(uppercase_unit))
    })
}

impl Document {
    pub fn new(version: Version) -> Self {
        let entries = BTreeMap::from([(0, Entry::new(root_name(), None, Kind::Storage))]);
        Self {
            version,
            entries,
            next_id: 1,
        }
    }

    pub fn from_entries(version: Version, entries: BTreeMap<Id, Entry>) -> Result<Self, Error> {
        let next_id = entries
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(Error::Limit)?;
        let document = Self {
            version,
            entries,
            next_id,
        };
        document.validate()?;
        Ok(document)
    }

    /// Check the model independently of the on-disk directory topology.
    pub fn validate(&self) -> Result<(), Error> {
        if self.entries.len() > MAX_ENTRIES {
            return Err(Error::Limit);
        }
        let root = self.entry(0)?;
        if root.parent.is_some()
            || root.kind != Kind::Storage
            || root.name != root_name()
            || root.created != 0
        {
            return Err(Error::InvalidTree);
        }
        let mut children = BTreeMap::<Id, Vec<Id>>::new();
        let mut total = 0usize;
        for (&id, entry) in &self.entries {
            if !valid_name(&entry.name) {
                return Err(Error::InvalidName);
            }
            if entry.kind == Kind::Storage && !entry.data.is_empty() {
                return Err(Error::InvalidKind);
            }
            if entry.kind == Kind::Stream
                && (entry.clsid != [0; 16] || entry.created != 0 || entry.modified != 0)
            {
                return Err(Error::InvalidKind);
            }
            total = total.checked_add(entry.data.len()).ok_or(Error::Limit)?;
            if total > MAX_BYTES {
                return Err(Error::Limit);
            }
            if id != 0 {
                let parent = entry.parent.ok_or(Error::InvalidTree)?;
                if self.entry(parent)?.kind != Kind::Storage {
                    return Err(Error::InvalidTree);
                }
                children.entry(parent).or_default().push(id);
            }
        }
        for siblings in children.values_mut() {
            siblings.sort_by(|a, b| cmp_name(&self.entries[a].name, &self.entries[b].name));
            if siblings.windows(2).any(|pair| {
                cmp_name(&self.entries[&pair[0]].name, &self.entries[&pair[1]].name)
                    == Ordering::Equal
            }) {
                return Err(Error::Exists);
            }
        }
        let mut reachable = BTreeSet::new();
        let mut pending = vec![0];
        while let Some(id) = pending.pop() {
            if !reachable.insert(id) {
                return Err(Error::InvalidTree);
            }
            if let Some(siblings) = children.get(&id) {
                pending.extend(siblings);
            }
        }
        if reachable.len() != self.entries.len() {
            return Err(Error::InvalidTree);
        }
        Ok(())
    }

    pub fn entry(&self, id: Id) -> Result<&Entry, Error> {
        self.entries.get(&id).ok_or(Error::NotFound)
    }

    pub fn entry_mut(&mut self, id: Id) -> Result<&mut Entry, Error> {
        self.entries.get_mut(&id).ok_or(Error::NotFound)
    }

    fn storage(&self, id: Id) -> Result<&Entry, Error> {
        let entry = self.entry(id)?;
        if entry.kind != Kind::Storage {
            return Err(Error::InvalidKind);
        }
        Ok(entry)
    }

    fn ensure_unique(&self, parent: Id, name: &[u16], except: Option<Id>) -> Result<(), Error> {
        self.storage(parent)?;
        if !valid_name(name) {
            return Err(Error::InvalidName);
        }
        if self.entries.iter().any(|(&id, entry)| {
            Some(id) != except
                && entry.parent == Some(parent)
                && cmp_name(&entry.name, name) == Ordering::Equal
        }) {
            return Err(Error::Exists);
        }
        Ok(())
    }

    pub fn create(&mut self, parent: Id, name: Vec<u16>, kind: Kind) -> Result<Id, Error> {
        self.ensure_unique(parent, &name, None)?;
        if self.entries.len() >= MAX_ENTRIES || self.next_id >= 0xffff_fffa {
            return Err(Error::Limit);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.entries
            .insert(id, Entry::new(name, Some(parent), kind));
        Ok(id)
    }

    pub fn find(&self, parent: Id, name: &[u16]) -> Result<Id, Error> {
        self.storage(parent)?;
        if !valid_name(name) {
            return Err(Error::InvalidName);
        }
        self.entries
            .iter()
            .find(|(_, entry)| {
                entry.parent == Some(parent) && cmp_name(&entry.name, name) == Ordering::Equal
            })
            .map(|(&id, _)| id)
            .ok_or(Error::NotFound)
    }

    pub fn children(&self, parent: Id) -> Result<Vec<Id>, Error> {
        self.storage(parent)?;
        let mut siblings: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(&id, entry)| (entry.parent == Some(parent)).then_some(id))
            .collect();
        siblings.sort_by(|a, b| cmp_name(&self.entries[a].name, &self.entries[b].name));
        Ok(siblings)
    }

    pub fn remove(&mut self, id: Id) -> Result<(), Error> {
        if id == 0 {
            return Err(Error::InvalidKind);
        }
        self.entry(id)?;
        let mut remove = BTreeSet::new();
        let mut pending = vec![id];
        while let Some(current) = pending.pop() {
            if !remove.insert(current) {
                return Err(Error::InvalidTree);
            }
            pending.extend(
                self.entries
                    .iter()
                    .filter_map(|(&child, entry)| (entry.parent == Some(current)).then_some(child)),
            );
        }
        for id in remove {
            self.entries.remove(&id);
        }
        Ok(())
    }

    pub fn rename(&mut self, id: Id, name: Vec<u16>) -> Result<(), Error> {
        let parent = self.entry(id)?.parent.ok_or(Error::InvalidKind)?;
        self.move_entry(id, parent, name)
    }

    pub fn move_entry(&mut self, id: Id, parent: Id, name: Vec<u16>) -> Result<(), Error> {
        if id == 0 {
            return Err(Error::InvalidKind);
        }
        self.entry(id)?;
        self.ensure_unique(parent, &name, Some(id))?;
        let mut ancestor = Some(parent);
        let mut seen = BTreeSet::new();
        while let Some(current) = ancestor {
            if current == id || !seen.insert(current) {
                return Err(Error::InvalidTree);
            }
            ancestor = self.entry(current)?.parent;
        }
        let entry = self.entry_mut(id)?;
        entry.parent = Some(parent);
        entry.name = name;
        Ok(())
    }

    pub fn resize(&mut self, id: Id, size: usize) -> Result<(), Error> {
        if self.entry(id)?.kind != Kind::Stream {
            return Err(Error::InvalidKind);
        }
        let total_other = self
            .entries
            .iter()
            .filter(|(other, _)| **other != id)
            .try_fold(0usize, |sum, (_, entry)| {
                sum.checked_add(entry.data.len()).ok_or(Error::Limit)
            })?;
        if size > MAX_BYTES.saturating_sub(total_other) {
            return Err(Error::Limit);
        }
        self.entry_mut(id)?.data.resize(size, 0);
        Ok(())
    }

    pub fn write(&mut self, id: Id, offset: usize, data: &[u8]) -> Result<(), Error> {
        let entry = self.entry(id)?;
        if entry.kind != Kind::Stream {
            return Err(Error::InvalidKind);
        }
        if data.is_empty() {
            return Ok(());
        }
        let end = offset.checked_add(data.len()).ok_or(Error::Limit)?;
        if end > entry.data.len() {
            self.resize(id, end)?;
        }
        self.entry_mut(id)?.data[offset..end].copy_from_slice(data);
        Ok(())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        codec::decode(bytes)
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        codec::encode(self)
    }
}

/// One on-disk sibling node in a compound directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RbNode {
    pub left: Option<Id>,
    pub right: Option<Id>,
    pub red: bool,
}

/// Construct a balanced sibling tree from identifiers ordered by `cmp_name`.
/// Nodes at the deepest level are red to equalize the black path lengths.
pub fn build_rb(sorted: &[Id]) -> (Option<Id>, BTreeMap<Id, RbNode>) {
    fn insert(
        sorted: &[Id],
        level: usize,
        red_level: usize,
        nodes: &mut BTreeMap<Id, RbNode>,
    ) -> Option<Id> {
        if sorted.is_empty() {
            return None;
        }
        let mid = sorted.len() / 2;
        let id = sorted[mid];
        let left = insert(&sorted[..mid], level + 1, red_level, nodes);
        let right = insert(&sorted[mid + 1..], level + 1, red_level, nodes);
        nodes.insert(
            id,
            RbNode {
                left,
                right,
                red: level == red_level,
            },
        );
        Some(id)
    }
    let mut nodes = BTreeMap::new();
    let red_level = sorted
        .len()
        .checked_ilog2()
        .map_or(0, |level| level as usize);
    // A singleton is the black root. For a perfect tree, adding one to the
    // red level makes every existing node black.
    let red_level = if sorted.len().saturating_add(1).is_power_of_two() {
        red_level + 1
    } else {
        red_level
    };
    let root = insert(sorted, 0, red_level, &mut nodes);
    (root, nodes)
}

/// Validate the mandatory [MS-CFB] 2.6.4 sibling constraints. Unequal black
/// path lengths are permitted by that format; newly written trees are balanced.
/// Traversal is iterative so a malformed or highly skewed input has bounded
/// call stack usage.
pub fn check_rb(
    root: Option<Id>,
    nodes: &BTreeMap<Id, RbNode>,
    names: &BTreeMap<Id, Vec<u16>>,
) -> Result<(), Error> {
    if nodes.len() > MAX_ENTRIES || names.len() != nodes.len() {
        return Err(Error::InvalidTree);
    }
    let mut visited = BTreeSet::new();
    let mut pending = Vec::new();
    if let Some(root) = root {
        pending.push((root, None, None, true));
    }
    while let Some((id, lower, upper, parent_red)) = pending.pop() {
        if !visited.insert(id) {
            return Err(Error::InvalidTree);
        }
        let node = nodes.get(&id).ok_or(Error::InvalidTree)?;
        let name = names.get(&id).ok_or(Error::InvalidTree)?;
        if !valid_name(name) || (parent_red && node.red) {
            return Err(Error::InvalidTree);
        }
        if lower.is_some_and(|bound| cmp_name(&names[&bound], name) != Ordering::Less)
            || upper.is_some_and(|bound| cmp_name(name, &names[&bound]) != Ordering::Less)
        {
            return Err(Error::InvalidTree);
        }
        if let Some(left) = node.left {
            pending.push((left, lower, Some(id), node.red));
        }
        if let Some(right) = node.right {
            pending.push((right, Some(id), upper, node.red));
        }
    }
    if visited.len() != nodes.len() {
        return Err(Error::InvalidTree);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> Vec<u16> {
        value.encode_utf16().collect()
    }

    #[test]
    fn length_and_simple_unicode_casing() {
        assert_eq!(cmp_name(&name("z"), &name("aa")), Ordering::Less);
        assert_eq!(cmp_name(&name("é"), &name("É")), Ordering::Equal);
        assert_eq!(cmp_name(&name("ς"), &name("Σ")), Ordering::Equal);
        assert_eq!(cmp_name(&[0x1f80], &[0x1f88]), Ordering::Equal);
        assert_ne!(cmp_name(&name("ß"), &name("SS")), Ordering::Equal);
        assert_ne!(cmp_name(&name("𐐀"), &name("𐐨")), Ordering::Equal);
        assert!(valid_name(&name("😀")));
        assert!(valid_name(&[0x61; 31]));
        assert!(!valid_name(&[0x61; 32]));
        for bad in ["", "a/b", "a\\b", "a:b", "a!b", "a\0b"] {
            assert!(!valid_name(&name(bad)));
        }
    }

    #[test]
    fn hierarchy_and_mutations() {
        let mut doc = Document::new(Version::V4);
        let outer = doc.create(0, name("Outer"), Kind::Storage).unwrap();
        let inner = doc.create(outer, name("Inner"), Kind::Storage).unwrap();
        let stream = doc.create(inner, name("É"), Kind::Stream).unwrap();
        assert_eq!(doc.find(inner, &name("é")), Ok(stream));
        assert_eq!(
            doc.create(inner, name("é"), Kind::Stream),
            Err(Error::Exists)
        );
        assert_eq!(
            doc.move_entry(outer, inner, name("Cycle")),
            Err(Error::InvalidTree)
        );
        doc.write(stream, 4094, &[1, 2, 3, 4]).unwrap();
        assert_eq!(doc.entry(stream).unwrap().data.len(), 4098);
        doc.resize(stream, 4095).unwrap();
        assert_eq!(doc.entry(stream).unwrap().data[4093..], [0, 1]);
        doc.move_entry(stream, outer, name("Moved")).unwrap();
        doc.rename(stream, name("mOVED")).unwrap();
        assert_eq!(doc.find(outer, &name("Moved")), Ok(stream));
        doc.validate().unwrap();
        doc.remove(outer).unwrap();
        assert_eq!(doc.entries.len(), 1);
        assert_eq!(doc.entry(stream), Err(Error::NotFound));
    }

    #[test]
    fn mutation_limits_leave_state_unchanged() {
        let mut doc = Document::new(Version::V3);
        let id = doc.create(0, name("Stream"), Kind::Stream).unwrap();
        doc.write(id, 2, &[1]).unwrap();
        let before = doc.clone();
        assert_eq!(doc.write(id, usize::MAX, &[1]), Err(Error::Limit));
        assert_eq!(doc.resize(id, MAX_BYTES + 1), Err(Error::Limit));
        assert_eq!(doc, before);
    }

    #[test]
    fn balanced_tree_for_many_cardinalities() {
        fn black_height(id: Option<Id>, nodes: &BTreeMap<Id, RbNode>) -> usize {
            let Some(id) = id else { return 1 };
            let node = nodes[&id];
            let left = black_height(node.left, nodes);
            let right = black_height(node.right, nodes);
            assert_eq!(left, right);
            left + usize::from(!node.red)
        }
        for count in 0..=128u32 {
            let sorted: Vec<_> = (1..=count).collect();
            let names = sorted
                .iter()
                .map(|&id| (id, name(&format!("{id:04}"))))
                .collect();
            let (root, nodes) = build_rb(&sorted);
            check_rb(root, &nodes, &names).unwrap();
            black_height(root, &nodes);
        }
    }

    #[test]
    fn directory_tree_rejects_cycle_and_bad_order() {
        let names = BTreeMap::from([(1, name("A")), (2, name("B"))]);
        let (root, mut nodes) = build_rb(&[1, 2]);
        nodes.get_mut(&1).unwrap().left = root;
        assert_eq!(check_rb(root, &nodes, &names), Err(Error::InvalidTree));
        let (root, nodes) = build_rb(&[2, 1]);
        assert_eq!(check_rb(root, &nodes, &names), Err(Error::InvalidTree));
    }
}

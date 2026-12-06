// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use xenora_cfb::{Document, Id, Kind, Version};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "xenora-cfb-oracle-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn python(operation: &str, version: &str, path: &Path) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle.py");
    let status = Command::new("python3")
        .arg(script)
        .arg(operation)
        .arg(version)
        .arg(path)
        .status()
        .expect("Python 3 must be installed to run the independent CFB oracle");
    assert!(status.success());
}

fn name(value: &str) -> Vec<u16> {
    value.encode_utf16().collect()
}

fn payload(size: usize, seed: usize) -> Vec<u8> {
    (0..size).map(|i| ((i * 13 + seed) % 251) as u8).collect()
}

struct Row {
    parent: usize,
    name: String,
    kind: Kind,
    data: Vec<u8>,
}

fn expected() -> Vec<Row> {
    let mut rows = vec![
        Row {
            parent: 0,
            name: "Outer".into(),
            kind: Kind::Storage,
            data: vec![],
        },
        Row {
            parent: 1,
            name: "Inner".into(),
            kind: Kind::Storage,
            data: vec![],
        },
    ];
    for (i, size) in [0, 1, 63, 64, 65, 4095, 4096, 4097, 8193]
        .into_iter()
        .enumerate()
    {
        rows.push(Row {
            parent: 2,
            name: format!("Data{i:02}"),
            kind: Kind::Stream,
            data: payload(size, i),
        });
    }
    for i in 0..40 {
        rows.push(Row {
            parent: 1,
            name: format!("Item{i:02}"),
            kind: Kind::Stream,
            data: payload(i + 1, i),
        });
    }
    rows.push(Row {
        parent: 1,
        name: "Éclair".into(),
        kind: Kind::Stream,
        data: b"unicode".to_vec(),
    });
    for name in ["ᾀ", "ß", "z", "𐐀", "𐐨"] {
        rows.push(Row {
            parent: 1,
            name: name.into(),
            kind: Kind::Stream,
            data: name.as_bytes().to_vec(),
        });
    }
    rows.push(Row {
        parent: 0,
        name: "Large".into(),
        kind: Kind::Stream,
        data: payload(16 * 1024 * 1024, 17),
    });
    rows
}

fn metadata(name: &str, kind: Kind) -> ([u8; 16], u32, u64, u64) {
    if kind == Kind::Stream {
        return ([0; 16], 0, 0, 0);
    }
    let seed = match name {
        "Root Entry" => 1,
        "Outer" => 2,
        "Inner" => 3,
        _ => panic!("unexpected storage"),
    };
    (
        std::array::from_fn(|index| seed + index as u8),
        u32::from(seed) * 17,
        if seed == 1 { 0 } else { u64::from(seed) * 100 },
        u64::from(seed) * 200,
    )
}
fn assign_meta(document: &mut Document, id: Id, name: &str, kind: Kind) {
    let (clsid, state, created, modified) = metadata(name, kind);
    let entry = document.entry_mut(id).unwrap();
    entry.clsid = clsid;
    entry.state_bits = state;
    entry.created = created;
    entry.modified = modified;
}
fn assert_meta(document: &Document, id: Id, name: &str, kind: Kind) {
    let entry = document.entry(id).unwrap();
    assert_eq!(
        (entry.clsid, entry.state_bits, entry.created, entry.modified),
        metadata(name, kind)
    );
}
fn verify(document: &Document, rows: &[Row]) {
    assert_eq!(document.entries.len(), rows.len() + 1);
    assert_meta(document, 0, "Root Entry", Kind::Storage);
    let mut ids: Vec<Id> = vec![0];
    for row in rows {
        let parent = ids[row.parent];
        let id = document.find(parent, &name(&row.name)).unwrap();
        let entry = document.entry(id).unwrap();
        assert_eq!(entry.name, name(&row.name));
        assert_eq!(entry.parent, Some(parent));
        assert_eq!(entry.kind, row.kind);
        assert_eq!(entry.data, row.data);
        assert_meta(document, id, &row.name, row.kind);
        ids.push(id);
    }
}

#[test]
fn reciprocal_python_oracle_v3_v4() {
    let scratch = Scratch::new();
    let rows = expected();
    for (version, label) in [(Version::V3, "3"), (Version::V4, "4")] {
        let source = scratch.0.join(format!("python-{label}.cfb"));
        python("write", label, &source);
        let image = std::fs::read(source).unwrap();
        let decoded = Document::decode(&image).unwrap();
        verify(&decoded, &rows);

        let roundtrip = scratch.0.join(format!("roundtrip-{label}.cfb"));
        std::fs::write(&roundtrip, decoded.encode().unwrap()).unwrap();
        python("check", label, &roundtrip);

        let mut document = Document::new(version);
        assign_meta(&mut document, 0, "Root Entry", Kind::Storage);
        let mut ids: Vec<Id> = vec![0];
        for row in &rows {
            let id = document
                .create(ids[row.parent], name(&row.name), row.kind)
                .unwrap();
            assign_meta(&mut document, id, &row.name, row.kind);
            if row.kind == Kind::Stream && !row.data.is_empty() {
                document.write(id, 0, &row.data).unwrap();
            }
            ids.push(id);
        }
        let target = scratch.0.join(format!("rust-{label}.cfb"));
        std::fs::write(&target, document.encode().unwrap()).unwrap();
        python("check", label, &target);
    }
}

#[test]
fn cutoff_migration_and_case_insensitive_lookup() {
    for version in [Version::V3, Version::V4] {
        let mut document = Document::new(version);
        let id = document.create(0, name("Éclair"), Kind::Stream).unwrap();
        assert_eq!(document.find(0, &name("éCLAIR")), Ok(id));
        let bytes = payload(4097, 42);
        document.write(id, 0, &bytes[..4095]).unwrap();
        let document = Document::decode(&document.encode().unwrap()).unwrap();
        let id = document.find(0, &name("Éclair")).unwrap();
        assert_eq!(document.entry(id).unwrap().data, bytes[..4095]);

        let mut document = document;
        document.write(id, 4095, &bytes[4095..]).unwrap();
        let document = Document::decode(&document.encode().unwrap()).unwrap();
        let id = document.find(0, &name("Éclair")).unwrap();
        assert_eq!(document.entry(id).unwrap().data, bytes);

        let mut document = document;
        document.resize(id, 63).unwrap();
        let document = Document::decode(&document.encode().unwrap()).unwrap();
        let id = document.find(0, &name("Éclair")).unwrap();
        assert_eq!(document.entry(id).unwrap().data, bytes[..63]);
    }
}

#[test]
fn bounded_input_variation() {
    let mut document = Document::new(Version::V3);
    let id = document.create(0, name("Stream"), Kind::Stream).unwrap();
    document.write(id, 0, &payload(4097, 2)).unwrap();
    let original = document.encode().unwrap();
    for length in (0..original.len()).step_by(31) {
        let _ = Document::decode(&original[..length]);
    }
    let mut state = 0x19278345u32;
    for _ in 0..128 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut image = original.clone();
        let offset = state as usize % image.len();
        image[offset] ^= (state >> 24) as u8 | 1;
        if let Ok(decoded) = Document::decode(&image) {
            let encoded = decoded.encode().unwrap();
            assert!(Document::decode(&encoded).is_ok());
        }
    }
}

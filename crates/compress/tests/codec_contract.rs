// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_compress::cab;
use xenora_compress::crc32::crc32;
use xenora_compress::lzms;
use xenora_compress::mszip;
use xenora_compress::xpress;
use xenora_compress::xpress_huff;
use xenora_compress::{Algorithm, compress_buffer, decompress_buffer, decompress_raw};

fn deterministic_input(len: usize) -> Vec<u8> {
    let mut out = Vec::new();
    while out.len() < len {
        out.extend_from_slice(b"abcabcxyzxyz-deterministic-");
        out.push((out.len() * 37) as u8);
    }
    out.truncate(len);
    out
}

#[test]
fn buffer_mode_round_trips_every_advertised_algorithm() {
    let input = deterministic_input(4096);
    for algorithm in [
        Algorithm::Mszip,
        Algorithm::Xpress,
        Algorithm::XpressHuff,
        Algorithm::Lzms,
    ] {
        let encoded = compress_buffer(algorithm, &input).unwrap();
        assert_eq!(
            decompress_buffer(algorithm, &encoded, input.len()).unwrap(),
            input,
            "{algorithm:?}"
        );
    }
}

#[test]
fn mszip_decodes_independent_python_zlib_fixed_vector() {
    // `zlib.compressobj(9, DEFLATE, -15)` over b"abc" produces this raw RFC
    // 1951 stream; the bytes are stable across zlib versions for this input.
    let encoded = [0x4b, 0x4c, 0x4a, 0x06, 0x00];
    let (plain, _) = mszip::inflate(&encoded, 3, b"").unwrap();
    assert_eq!(plain, b"abc");
}

#[test]
fn truncation_and_corruption_never_panic() {
    let input = deterministic_input(1024);
    let xpress_encoded = xpress::compress(&input).unwrap();
    let huff_encoded = xpress_huff::compress(&input).unwrap();
    let mszip_encoded = mszip::compress(&input).unwrap();
    for len in 0..xpress_encoded.len().min(512) {
        let _ = xpress::decompress(&xpress_encoded[..len], input.len());
    }
    for len in 0..huff_encoded.len().min(512) {
        let _ = xpress_huff::decompress(&huff_encoded[..len], input.len());
    }
    for len in 0..mszip_encoded.len().min(512) {
        let _ = mszip::decompress(&mszip_encoded[..len], input.len(), b"");
    }
    let mut lzms_input = Vec::new();
    for _ in 0..100 {
        lzms_input.extend_from_slice(b"abcabcabcxyzxyzxyz");
    }
    let lzms_encoded = lzms::compress(&lzms_input).unwrap();
    for len in 0..lzms_encoded.len() {
        let _ = lzms::decompress(&lzms_encoded[..len], lzms_input.len());
    }
    for index in [0, 1, 2, 3, 6, 7, 8, 23, 24] {
        for algorithm in [Algorithm::Xpress, Algorithm::Mszip] {
            let mut corrupted = compress_buffer(algorithm, &input).unwrap();
            if index < corrupted.len() {
                corrupted[index] ^= 0x5a;
            }
            let _ = decompress_buffer(algorithm, &corrupted, input.len());
        }
    }
}

#[test]
fn uncompressed_cabinet_extracts_two_files() {
    let first = b"first\n";
    let second = b"second-payload\n";
    let payload = [first.as_slice(), second.as_slice()].concat();
    let names = [b"one.txt\0".as_slice(), b"two.txt\0".as_slice()];
    let files_offset = 36 + 8;
    let data_offset = files_offset + (16 + names[0].len()) + (16 + names[1].len());
    let total = data_offset + 8 + payload.len();
    let mut archive = Vec::new();
    archive.extend_from_slice(b"MSCF\0\0\0\0");
    archive.extend_from_slice(&(total as u32).to_le_bytes());
    archive.extend_from_slice(&0u32.to_le_bytes());
    archive.extend_from_slice(&(files_offset as u32).to_le_bytes());
    archive.extend_from_slice(&0u32.to_le_bytes());
    archive.extend_from_slice(&[3, 1]);
    archive.extend_from_slice(&1u16.to_le_bytes());
    archive.extend_from_slice(&2u16.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&0x5150u16.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&(data_offset as u32).to_le_bytes());
    archive.extend_from_slice(&1u16.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    for (name, data, offset) in [
        (names[0], first.as_slice(), 0usize),
        (names[1], second.as_slice(), first.len()),
    ] {
        archive.extend_from_slice(&(data.len() as u32).to_le_bytes());
        archive.extend_from_slice(&(offset as u32).to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0x211eu16.to_le_bytes());
        archive.extend_from_slice(&0x6d42u16.to_le_bytes());
        archive.extend_from_slice(&0x20u16.to_le_bytes());
        archive.extend_from_slice(name);
    }
    archive.extend_from_slice(&crc32(&payload).to_le_bytes());
    archive.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    archive.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    archive.extend_from_slice(&payload);
    assert_eq!(archive.len(), total);

    let parsed = cab::parse(&archive).unwrap();
    assert_eq!(parsed.files.len(), 2);
    assert_eq!(parsed.extract("one.txt").unwrap(), first);
    assert_eq!(parsed.extract("two.txt").unwrap(), second);

    let mut corrupted = archive.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 1;
    assert!(cab::parse(&corrupted).is_err());
}

#[test]
fn lzms_compressed_block_round_trips() {
    let mut input = Vec::new();
    for _ in 0..200 {
        input.extend_from_slice(b"abcabcabcxyzxyzxyz");
    }
    let encoded = lzms::compress(&input).unwrap();
    assert!(encoded.len() < input.len());
    assert_ne!(encoded, input);
    assert_eq!(lzms::decompress(&encoded, input.len()).unwrap(), input);
}

#[test]
fn raw_stored_representations_round_trip() {
    let input = deterministic_input(300);
    for algorithm in [
        Algorithm::Mszip,
        Algorithm::Xpress,
        Algorithm::XpressHuff,
        Algorithm::Lzms,
    ] {
        assert_eq!(
            decompress_raw(algorithm, &input, input.len(), b"").unwrap(),
            input
        );
    }
}

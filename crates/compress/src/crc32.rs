// SPDX-License-Identifier: GPL-3.0-or-later
//! Small independent CRC-32 (IEEE reflected) implementation.

const fn table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            bit += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static TABLE: [u32; 256] = table();

pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut value = !crc;
    for &byte in data {
        value = TABLE[((value ^ u32::from(byte)) & 0xff) as usize] ^ (value >> 8);
    }
    !value
}

pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

#[cfg(test)]
mod tests {
    use super::crc32;

    #[test]
    fn ieee_vector() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Legacy lstrcmpA/lstrcmpiA comparison. Explicit NLS comparisons use xenora-nls.

/// ASCII letter fold shared by the case-insensitive comparisons.
pub(super) fn fold(byte: u8) -> u8 {
    byte.to_ascii_lowercase()
}

/// Ordinal comparison of two byte strings, optionally ASCII case-folded.
/// Returns negative, zero or positive like the pages document.
pub(super) fn compare_bytes(left: &[u8], right: &[u8], ignore_case: bool) -> i32 {
    for (a, b) in left.iter().zip(right.iter()) {
        let (a, b) = if ignore_case {
            (fold(*a), fold(*b))
        } else {
            (*a, *b)
        };
        if a != b {
            return if a < b { -1 } else { 1 };
        }
    }
    (left.len() as i64 - right.len() as i64).signum() as i32
}

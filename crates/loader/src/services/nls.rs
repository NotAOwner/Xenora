// SPDX-License-Identifier: GPL-3.0-or-later
//! Win32 NLS guest adapters for the original Unicode and locale primitives.
//! All output lengths are checked before publication to guest memory.

use super::{ServicesState, codepages};
use crate::cpu::ExitReason;
use crate::imports::{CallbackStart, CallbackStep, CallbackTask};
use crate::memory::GuestMemory;
use crate::runtime::ServiceContext;
use std::cmp::Ordering;
use std::sync::Arc;
use xenora_nls::{NlsError, classification, collation, locale, normalization, number};

pub(super) const INVALID_PARAMETER: u32 = 87;
pub(super) const INVALID_FLAGS: u32 = 1004;
pub(super) const NOACCESS: u32 = 998;
pub(super) const INSUFFICIENT: u32 = 122;
pub(super) const INVALID_UNICODE: u32 = 1113;
const MAX_UNITS: usize = 1_048_576;
const RETURN_NUMBER: u32 = 0x2000_0000;
const NO_USER_OVERRIDE: u32 = 0x8000_0000;
const USE_CP_ACP: u32 = 0x4000_0000;
const ALLOW_NEUTRAL: u32 = 0x0800_0000;
const SYS_DEFAULT: &str = "!x-sys-default-locale";

type Outcome<T> = Result<T, ExitReason>;
pub(super) type GuestResult<T> = Result<T, u32>;

pub(super) fn error(error: NlsError) -> u32 {
    match error {
        NlsError::InvalidParameter => INVALID_PARAMETER,
        NlsError::InvalidFlags => INVALID_FLAGS,
        NlsError::InvalidUnicode => INVALID_UNICODE,
        NlsError::InvalidName => 123,
        NlsError::InsufficientBuffer => INSUFFICIENT,
        NlsError::Overflow => 534,
        NlsError::Unsupported => 50,
        NlsError::InvalidTime => 1901,
    }
}

pub(super) fn finish<T>(
    ctx: &mut ServiceContext<'_>,
    result: GuestResult<T>,
    failure: T,
) -> Outcome<T> {
    match result {
        Ok(value) => Ok(value),
        Err(code) => ctx.state.fail(ctx.teb, code, failure),
    }
}

/// Read an explicitly counted or NUL-terminated UTF-16 span. The implicit
/// terminator is retained if requested. A short/unmapped span is a failure.
pub(super) fn wide_units(
    memory: &GuestMemory,
    address: u64,
    count: i32,
    include_nul: bool,
) -> GuestResult<Vec<u16>> {
    if address == 0 || count < -1 || count as i64 > MAX_UNITS as i64 {
        return Err(INVALID_PARAMETER);
    }
    if count == -1 {
        let mut units = Vec::new();
        for index in 0..MAX_UNITS {
            let at = address.checked_add(index as u64 * 2).ok_or(NOACCESS)?;
            let unit = memory.read_u16(at).map_err(|_| NOACCESS)?;
            if unit == 0 {
                if include_nul {
                    units.push(0);
                }
                return Ok(units);
            }
            units.push(unit);
        }
        return Err(INVALID_PARAMETER);
    }
    let mut bytes = vec![0; count as usize * 2];
    memory
        .read_bytes(address, &mut bytes)
        .map_err(|_| NOACCESS)?;
    Ok(bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect())
}

pub(super) fn wide_text(
    memory: &GuestMemory,
    address: u64,
    count: i32,
    include_nul: bool,
) -> GuestResult<String> {
    normalization::decode_utf16(&wide_units(memory, address, count, include_nul)?).map_err(error)
}

fn narrow_units(
    memory: &GuestMemory,
    address: u64,
    count: i32,
    include_nul: bool,
) -> GuestResult<Vec<u16>> {
    if address == 0 || count < -1 || count as i64 > MAX_UNITS as i64 {
        return Err(INVALID_PARAMETER);
    }
    let mut bytes = Vec::new();
    if count < 0 {
        for index in 0..MAX_UNITS {
            let byte = memory
                .read_u8(address.checked_add(index as u64).ok_or(NOACCESS)?)
                .map_err(|_| NOACCESS)?;
            if byte == 0 {
                if include_nul {
                    bytes.push(0);
                }
                return narrow_decode(&bytes);
            }
            bytes.push(byte);
        }
        return Err(INVALID_PARAMETER);
    } else {
        bytes.resize(count as usize, 0);
        memory
            .read_bytes(address, &mut bytes)
            .map_err(|_| NOACCESS)?;
    }
    narrow_decode(&bytes)
}

fn narrow_decode(bytes: &[u8]) -> GuestResult<Vec<u16>> {
    let page = codepages::resolve(codepages::ansi_page()).ok_or(INVALID_PARAMETER)?;
    let (units, invalid) = codepages::decode(page, bytes);
    if !invalid.is_empty() {
        return Err(INVALID_UNICODE);
    }
    Ok(units)
}

fn narrow_text(
    memory: &GuestMemory,
    address: u64,
    count: i32,
    include_nul: bool,
) -> GuestResult<String> {
    normalization::decode_utf16(&narrow_units(memory, address, count, include_nul)?).map_err(error)
}

pub(super) fn write_bytes(
    memory: &mut GuestMemory,
    address: u64,
    capacity: i32,
    bytes: &[u8],
    unit_size: usize,
) -> GuestResult<i32> {
    if capacity < 0 {
        return Err(INVALID_PARAMETER);
    }
    let required = i32::try_from(bytes.len() / unit_size).map_err(|_| INVALID_PARAMETER)?;
    if capacity == 0 {
        return Ok(required);
    }
    if capacity < required || address == 0 {
        return Err(INSUFFICIENT);
    }
    if !memory.can_write(address, bytes.len()) {
        return Err(NOACCESS);
    }
    memory.write_bytes(address, bytes).map_err(|_| NOACCESS)?;
    Ok(required)
}

pub(super) fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

pub(super) fn write_wide(
    memory: &mut GuestMemory,
    address: u64,
    capacity: i32,
    text: &str,
) -> GuestResult<i32> {
    write_bytes(memory, address, capacity, &utf16_bytes(text), 2)
}

fn write_ansi(
    memory: &mut GuestMemory,
    address: u64,
    capacity: i32,
    text: &str,
) -> GuestResult<i32> {
    let page = codepages::resolve(codepages::ansi_page()).ok_or(INVALID_PARAMETER)?;
    let units: Vec<u16> = text.encode_utf16().collect();
    let (bytes, _) = codepages::encode(page, &units, b'?');
    write_bytes(memory, address, capacity, &bytes, 1)
}

pub(super) fn name(memory: &GuestMemory, address: u64) -> GuestResult<String> {
    if address == 0 {
        return Ok("en-US".into());
    }
    let text = wide_text(memory, address, -1, false)?;
    if text.eq_ignore_ascii_case(SYS_DEFAULT) {
        Ok("en-US".into())
    } else {
        Ok(text)
    }
}

pub(super) fn locale_at(
    memory: &GuestMemory,
    address: u64,
) -> GuestResult<&'static locale::Locale> {
    locale::by_name(&name(memory, address)?).ok_or(INVALID_PARAMETER)
}

fn by_lcid(lcid: u32) -> GuestResult<&'static locale::Locale> {
    locale::by_lcid(lcid).ok_or(INVALID_PARAMETER)
}

pub(crate) fn locale_name_to_lcid(
    ctx: &mut ServiceContext<'_>,
    locale_name: u64,
    flags: u32,
) -> Outcome<u32> {
    let result = (|| {
        if flags & !ALLOW_NEUTRAL != 0 {
            return Err(INVALID_FLAGS);
        }
        locale::name_to_lcid(&name(ctx.memory, locale_name)?, flags & ALLOW_NEUTRAL != 0)
            .ok_or(INVALID_PARAMETER)
    })();
    finish(ctx, result, 0)
}

pub(crate) fn lcid_to_locale_name(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    output: u64,
    count: i32,
    flags: u32,
) -> Outcome<i32> {
    let result = (|| {
        if flags & !ALLOW_NEUTRAL != 0 {
            return Err(INVALID_FLAGS);
        }
        let mut text = locale::lcid_to_name(lcid, flags & ALLOW_NEUTRAL != 0)
            .ok_or(INVALID_PARAMETER)?
            .to_owned();
        text.push('\0');
        write_wide(ctx.memory, output, count, &text)
    })();
    finish(ctx, result, 0)
}

pub(crate) fn is_valid_locale_name(ctx: &mut ServiceContext<'_>, address: u64) -> Outcome<bool> {
    Ok(
        address != 0
            && name(ctx.memory, address).is_ok_and(|text| locale::by_name(&text).is_some()),
    )
}

pub(crate) fn is_valid_locale(
    _ctx: &mut ServiceContext<'_>,
    lcid: u32,
    flags: u32,
) -> Outcome<bool> {
    Ok(matches!(flags, 1 | 2) && locale::by_lcid(lcid).is_some())
}

pub(crate) fn resolve_locale_name(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| {
        let mut text = locale::resolve_name(&name(ctx.memory, address)?)
            .ok_or(INVALID_PARAMETER)?
            .to_owned();
        text.push('\0');
        write_wide(ctx.memory, output, count, &text)
    })();
    finish(ctx, result, 0)
}

fn locale_info(
    ctx: &mut ServiceContext<'_>,
    loc: &locale::Locale,
    kind: u32,
    output: u64,
    count: i32,
    wide: bool,
) -> GuestResult<i32> {
    let value = locale::info(loc, kind & !(RETURN_NUMBER | NO_USER_OVERRIDE | USE_CP_ACP))
        .ok_or(INVALID_PARAMETER)?;
    if kind & RETURN_NUMBER != 0 {
        let locale::LocaleValue::Number(value) = value else {
            return Err(INVALID_PARAMETER);
        };
        return write_bytes(
            ctx.memory,
            output,
            count,
            &value.to_le_bytes(),
            if wide { 2 } else { 1 },
        );
    }
    let mut text = match value {
        locale::LocaleValue::Text(text) => text.to_owned(),
        locale::LocaleValue::Number(n)
            if matches!(
                kind & !(RETURN_NUMBER | NO_USER_OVERRIDE | USE_CP_ACP),
                1 | 9
            ) =>
        {
            format!("{n:04x}")
        }
        locale::LocaleValue::Number(n) => n.to_string(),
    };
    text.push('\0');
    if wide {
        write_wide(ctx.memory, output, count, &text)
    } else {
        write_ansi(ctx.memory, output, count, &text)
    }
}

pub(crate) fn get_locale_info_ex(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    kind: u32,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| {
        locale_info(
            ctx,
            locale_at(ctx.memory, address)?,
            kind,
            output,
            count,
            true,
        )
    })();
    finish(ctx, result, 0)
}
pub(crate) fn get_locale_info_w(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    kind: u32,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| locale_info(ctx, by_lcid(lcid)?, kind, output, count, true))();
    finish(ctx, result, 0)
}
pub(crate) fn get_locale_info_a(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    kind: u32,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| locale_info(ctx, by_lcid(lcid)?, kind, output, count, false))();
    finish(ctx, result, 0)
}

fn cstr(order: Ordering) -> i32 {
    match order {
        Ordering::Less => 1,
        Ordering::Equal => 2,
        Ordering::Greater => 3,
    }
}

#[allow(clippy::too_many_arguments)]
fn compare_strings(
    ctx: &mut ServiceContext<'_>,
    loc: &locale::Locale,
    wide: bool,
    flags: u32,
    left: u64,
    left_count: i32,
    right: u64,
    right_count: i32,
) -> GuestResult<i32> {
    let reader = if wide { wide_text } else { narrow_text };
    let a = reader(ctx.memory, left, left_count, false)?;
    let b = reader(ctx.memory, right, right_count, false)?;
    collation::compare(&a, &b, loc.name, flags)
        .map(cstr)
        .map_err(error)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn compare_string_a(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    flags: u32,
    left: u64,
    left_count: i32,
    right: u64,
    right_count: i32,
) -> Outcome<i32> {
    let result = (|| {
        compare_strings(
            ctx,
            by_lcid(lcid)?,
            false,
            flags,
            left,
            left_count,
            right,
            right_count,
        )
    })();
    finish(ctx, result, 0)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn compare_string_w(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    flags: u32,
    left: u64,
    left_count: i32,
    right: u64,
    right_count: i32,
) -> Outcome<i32> {
    let result = (|| {
        compare_strings(
            ctx,
            by_lcid(lcid)?,
            true,
            flags,
            left,
            left_count,
            right,
            right_count,
        )
    })();
    finish(ctx, result, 0)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn compare_string_ex(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    flags: u32,
    left: u64,
    left_count: i32,
    right: u64,
    right_count: i32,
    version: u64,
    reserved: u64,
    sort_handle: u64,
) -> Outcome<i32> {
    let result = (|| {
        if version != 0 || reserved != 0 || sort_handle != 0 {
            return Err(INVALID_PARAMETER);
        }
        compare_strings(
            ctx,
            locale_at(ctx.memory, address)?,
            true,
            flags,
            left,
            left_count,
            right,
            right_count,
        )
    })();
    finish(ctx, result, 0)
}
pub(crate) fn compare_string_ordinal(
    ctx: &mut ServiceContext<'_>,
    left: u64,
    left_count: i32,
    right: u64,
    right_count: i32,
    ignore_case: u32,
) -> Outcome<i32> {
    let result = (|| {
        if ignore_case > 1 {
            return Err(INVALID_PARAMETER);
        }
        let a = wide_units(ctx.memory, left, left_count, false)?;
        let b = wide_units(ctx.memory, right, right_count, false)?;
        let order = if ignore_case == 0 {
            // Binary comparison uses WCHAR code units, even unpaired surrogates.
            a.cmp(&b)
        } else {
            collation::compare_ordinal_units(&a, &b)
        };
        Ok(cstr(order))
    })();
    finish(ctx, result, 0)
}

pub(crate) fn get_string_type_w(
    ctx: &mut ServiceContext<'_>,
    kind: u32,
    source: u64,
    count: i32,
    output: u64,
) -> Outcome<bool> {
    let result = (|| {
        if source == output {
            return Err(INVALID_PARAMETER);
        }
        let text = wide_text(ctx.memory, source, count.max(-1), true)?;
        let values = classification::classify(&text, kind).map_err(error)?;
        let bytes: Vec<u8> = values.into_iter().flat_map(u16::to_le_bytes).collect();
        if output == 0 || !ctx.memory.can_write(output, bytes.len()) {
            return Err(NOACCESS);
        }
        ctx.memory
            .write_bytes(output, &bytes)
            .map_err(|_| NOACCESS)?;
        Ok(true)
    })();
    finish(ctx, result, false)
}

#[allow(clippy::too_many_arguments)]
fn map_string(
    ctx: &mut ServiceContext<'_>,
    loc: &locale::Locale,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    destination_count: i32,
) -> GuestResult<i32> {
    if count == 0 {
        return Err(INVALID_PARAMETER);
    }
    if source == destination
        && destination_count != 0
        && !matches!(
            flags & !collation::LCMAP_LINGUISTIC_CASING,
            collation::LCMAP_UPPERCASE | collation::LCMAP_LOWERCASE
        )
    {
        return Err(INVALID_PARAMETER);
    }
    let count = count.max(-1);
    if flags & collation::LCMAP_SORTKEY != 0 {
        let mut text = wide_text(ctx.memory, source, count, false)?;
        if text.ends_with('\0') {
            text.pop();
        }
        let key = collation::sort_key(&text, loc.name, flags).map_err(error)?;
        return write_bytes(ctx.memory, destination, destination_count, &key, 1);
    }
    let text = wide_text(ctx.memory, source, count, true)?;
    let mapped = if flags == collation::LCMAP_BYTEREV {
        text
    } else {
        collation::map(&text, loc.name, flags & !collation::LCMAP_BYTEREV).map_err(error)?
    };
    let mut bytes = utf16_bytes(&mapped);
    if flags & collation::LCMAP_BYTEREV != 0 {
        for chunk in bytes.as_chunks_mut::<2>().0 {
            chunk.swap(0, 1);
        }
    }
    write_bytes(ctx.memory, destination, destination_count, &bytes, 2)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn lcmap_string_w(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    destination_count: i32,
) -> Outcome<i32> {
    let result = (|| {
        map_string(
            ctx,
            by_lcid(lcid)?,
            flags,
            source,
            count,
            destination,
            destination_count,
        )
    })();
    finish(ctx, result, 0)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn lcmap_string_ex(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    destination_count: i32,
    version: u64,
    reserved: u64,
    sort_handle: u64,
) -> Outcome<i32> {
    let result = (|| {
        if version != 0 || reserved != 0 || sort_handle != 0 {
            return Err(INVALID_PARAMETER);
        }
        map_string(
            ctx,
            locale_at(ctx.memory, address)?,
            flags,
            source,
            count,
            destination,
            destination_count,
        )
    })();
    finish(ctx, result, 0)
}

fn fold_string(
    ctx: &mut ServiceContext<'_>,
    wide: bool,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    destination_count: i32,
) -> GuestResult<i32> {
    if source == destination {
        return Err(INVALID_PARAMETER);
    }
    let reader = if wide { wide_text } else { narrow_text };
    let text = reader(ctx.memory, source, count.max(-1), true)?;
    let mapped = collation::fold(&text, flags).map_err(error)?;
    if wide {
        write_wide(ctx.memory, destination, destination_count, &mapped)
    } else {
        write_ansi(ctx.memory, destination, destination_count, &mapped)
    }
}
pub(crate) fn fold_string_w(
    ctx: &mut ServiceContext<'_>,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    destination_count: i32,
) -> Outcome<i32> {
    let result = fold_string(
        ctx,
        true,
        flags,
        source,
        count,
        destination,
        destination_count,
    );
    finish(ctx, result, 0)
}
pub(crate) fn fold_string_a(
    ctx: &mut ServiceContext<'_>,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    destination_count: i32,
) -> Outcome<i32> {
    let result = fold_string(
        ctx,
        false,
        flags,
        source,
        count,
        destination,
        destination_count,
    );
    finish(ctx, result, 0)
}

// Find a linguistically equal substring at scalar boundaries. Limit the
// compared text and total candidate characters to bound quadratic searches.
const FIND_STARTS: u32 = 0x0010_0000;
const FIND_ENDS: u32 = 0x0020_0000;
const FIND_FROM_START: u32 = 0x0040_0000;
const FIND_FROM_END: u32 = 0x0080_0000;
const FIND_DIRECTIONS: u32 = FIND_STARTS | FIND_ENDS | FIND_FROM_START | FIND_FROM_END;
fn find_text(
    loc: &locale::Locale,
    flags: u32,
    source: &str,
    value: &str,
) -> GuestResult<Option<(i32, i32)>> {
    let direction = flags & FIND_DIRECTIONS;
    if direction.count_ones() > 1 {
        return Err(INVALID_FLAGS);
    }
    let compare_flags = flags & !FIND_DIRECTIONS;
    const FILTERS: u32 = collation::NORM_IGNORECASE
        | collation::NORM_IGNORENONSPACE
        | collation::NORM_IGNORESYMBOLS
        | collation::LINGUISTIC_IGNORECASE
        | collation::NORM_IGNOREKANATYPE
        | collation::NORM_IGNOREWIDTH
        | collation::LINGUISTIC_CASING;
    if compare_flags & !FILTERS != 0 {
        return Err(INVALID_FLAGS);
    }
    if source.len() > 4096 || value.len() > 4096 || value.is_empty() {
        return Err(INVALID_PARAMETER);
    }
    let key = collation::sort_key(value, loc.name, compare_flags).map_err(error)?;
    let boundaries: Vec<usize> = source
        .char_indices()
        .map(|(at, _)| at)
        .chain([source.len()])
        .collect();
    let mut budget = 2_000_000usize;
    let mut starts: Vec<usize> = (0..boundaries.len().saturating_sub(1)).collect();
    if direction == FIND_FROM_END || direction == FIND_ENDS {
        starts.reverse();
    }
    for start in starts {
        if direction == FIND_STARTS && start != 0 {
            break;
        }
        for end in start + 1..boundaries.len() {
            if direction == FIND_ENDS && end + 1 != boundaries.len() {
                continue;
            }
            let a = boundaries[start];
            let b = boundaries[end];
            budget = budget.checked_sub(b - a).ok_or(INVALID_PARAMETER)?;
            let candidate = &source[a..b];
            if collation::sort_key(candidate, loc.name, compare_flags).map_err(error)? == key {
                return Ok(Some((
                    source[..a].encode_utf16().count() as i32,
                    candidate.encode_utf16().count() as i32,
                )));
            }
        }
    }
    Ok(None)
}
#[allow(clippy::too_many_arguments)]
fn find_string(
    ctx: &mut ServiceContext<'_>,
    loc: &locale::Locale,
    flags: u32,
    source: u64,
    source_count: i32,
    value: u64,
    value_count: i32,
    found: u64,
) -> GuestResult<i32> {
    if source_count == 0 || value_count == 0 {
        return Err(INVALID_PARAMETER);
    }
    let s = wide_text(ctx.memory, source, source_count, false)?;
    let v = wide_text(ctx.memory, value, value_count, false)?;
    let answer = find_text(loc, flags, &s, &v)?;
    if let Some((offset, len)) = answer {
        if found != 0 {
            ctx.memory
                .write_u32(found, len as u32)
                .map_err(|_| NOACCESS)?;
        }
        Ok(offset)
    } else {
        Ok(-1)
    }
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_nls_string(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    flags: u32,
    source: u64,
    source_count: i32,
    value: u64,
    value_count: i32,
    found: u64,
) -> Outcome<i32> {
    let result = (|| {
        find_string(
            ctx,
            by_lcid(lcid)?,
            flags,
            source,
            source_count,
            value,
            value_count,
            found,
        )
    })();
    if result == Ok(-1) {
        return ctx.state.fail(ctx.teb, 0, -1);
    }
    finish(ctx, result, -1)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_nls_string_ex(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    flags: u32,
    source: u64,
    source_count: i32,
    value: u64,
    value_count: i32,
    found: u64,
    version: u64,
    reserved: u64,
    sort_handle: u64,
) -> Outcome<i32> {
    let result = (|| {
        if version != 0 || reserved != 0 || sort_handle != 0 {
            return Err(INVALID_PARAMETER);
        }
        find_string(
            ctx,
            locale_at(ctx.memory, address)?,
            flags,
            source,
            source_count,
            value,
            value_count,
            found,
        )
    })();
    if result == Ok(-1) {
        return ctx.state.fail(ctx.teb, 0, -1);
    }
    finish(ctx, result, -1)
}

struct LocaleEnumeration {
    names: Vec<(&'static str, u32)>,
    next: usize,
    scratch: u64,
    callback: u64,
    param: u64,
}
impl LocaleEnumeration {
    fn step(&mut self, memory: &mut GuestMemory) -> Outcome<CallbackStep> {
        let Some(&(name, flags)) = self.names.get(self.next) else {
            return Ok(CallbackStep::Return(1));
        };
        self.next += 1;
        let mut name = name.to_owned();
        name.push('\0');
        let bytes = utf16_bytes(&name);
        // The callback dispatcher reserves 16 bytes. The catalogue names fit.
        if bytes.len() > 16 {
            return Err(ExitReason::IllegalInstruction(0xfe));
        }
        memory
            .write_bytes(self.scratch, &bytes)
            .map_err(ExitReason::MemoryFault)?;
        Ok(CallbackStep::Call {
            entry: self.callback,
            args: [self.scratch, u64::from(flags), self.param, 0],
        })
    }
}
impl CallbackTask for LocaleEnumeration {
    fn resume(
        &mut self,
        result: u64,
        _teb: u64,
        memory: &mut GuestMemory,
    ) -> Outcome<CallbackStep> {
        if result as u32 == 0 {
            return Ok(CallbackStep::Return(1));
        };
        self.step(memory)
    }
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn enum_system_locales_ex(
    state: &Arc<ServicesState>,
    memory: &mut GuestMemory,
    teb: u64,
    scratch: u64,
    callback: u64,
    flags: u32,
    param: u64,
    reserved: u64,
) -> Outcome<CallbackStart> {
    if callback == 0 || reserved != 0 || flags & !0x3f != 0 {
        state.fail(
            teb,
            if callback == 0 || reserved != 0 {
                INVALID_PARAMETER
            } else {
                INVALID_FLAGS
            },
            0u64,
        )?;
        return Ok(CallbackStart::Return(0));
    }
    let mut names = Vec::new();
    // ISO language neutrals are distinct from the catalogue's specific selections.
    let sources = flags & 0xf;
    let kinds = flags & 0x30;
    if sources == 0 || sources & 1 != 0 {
        if kinds == 0 || kinds & 0x10 != 0 {
            for loc in locale::LOCALES {
                if let Some((lang, _)) = loc.name.split_once('-')
                    && !names.iter().any(|(candidate, _)| *candidate == lang)
                {
                    names.push((lang, 0x11));
                }
            }
        }
        if kinds == 0 || kinds & 0x20 != 0 {
            for loc in locale::LOCALES {
                names.push((loc.name, 0x21));
            }
        }
    }
    let mut task = LocaleEnumeration {
        names,
        next: 0,
        scratch,
        callback,
        param,
    };
    match task.step(memory)? {
        CallbackStep::Return(value) => Ok(CallbackStart::Return(value)),
        CallbackStep::Call { entry, args } => Ok(CallbackStart::Call {
            task: Box::new(task),
            entry,
            args,
        }),
    }
}

fn format_flags(flags: u32, format: u64) -> GuestResult<()> {
    if flags & !NO_USER_OVERRIDE != 0 || (format != 0 && flags != 0) {
        return Err(INVALID_FLAGS);
    }
    Ok(())
}
fn read_u32(memory: &GuestMemory, address: u64, offset: u64) -> GuestResult<u32> {
    memory
        .read_u32(address.checked_add(offset).ok_or(NOACCESS)?)
        .map_err(|_| NOACCESS)
}
fn read_u64(memory: &GuestMemory, address: u64, offset: u64) -> GuestResult<u64> {
    memory
        .read_u64(address.checked_add(offset).ok_or(NOACCESS)?)
        .map_err(|_| NOACCESS)
}

#[allow(clippy::too_many_arguments)]
fn number_result(
    ctx: &mut ServiceContext<'_>,
    loc: &locale::Locale,
    flags: u32,
    value: u64,
    format: u64,
    output: u64,
    count: i32,
    currency: bool,
) -> GuestResult<i32> {
    format_flags(flags, format)?;
    let value = wide_text(ctx.memory, value, -1, false)?;
    let mut result = if format == 0 {
        if currency {
            number::currency_format(&value, &number::CurrencyFormat::for_locale(loc))
        } else {
            number::number_format(&value, &number::NumberFormat::for_locale(loc))
        }
    } else {
        // Native Win64 NUMBERFMTW and CURRENCYFMTW have two aligned pointers
        // after the first three DWORDs. Currency adds a third pointer at 40.
        let digits = read_u32(ctx.memory, format, 0)?;
        let leading = read_u32(ctx.memory, format, 4)?;
        if leading > 1 {
            return Err(INVALID_PARAMETER);
        }
        let grouping = read_u32(ctx.memory, format, 8)?;
        let decimal = wide_text(ctx.memory, read_u64(ctx.memory, format, 16)?, -1, false)?;
        let thousand = wide_text(ctx.memory, read_u64(ctx.memory, format, 24)?, -1, false)?;
        let negative_order = read_u32(ctx.memory, format, 32)?;
        if currency {
            let positive_order = read_u32(ctx.memory, format, 36)?;
            let symbol = wide_text(ctx.memory, read_u64(ctx.memory, format, 40)?, -1, false)?;
            number::currency_format(
                &value,
                &number::CurrencyFormat {
                    digits,
                    leading_zero: leading != 0,
                    grouping,
                    decimal: &decimal,
                    thousand: &thousand,
                    negative_order,
                    positive_order,
                    symbol: &symbol,
                },
            )
        } else {
            number::number_format(
                &value,
                &number::NumberFormat {
                    digits,
                    leading_zero: leading != 0,
                    grouping,
                    decimal: &decimal,
                    thousand: &thousand,
                    negative_order,
                },
            )
        }
    }
    .map_err(error)?;
    result.push('\0');
    write_wide(ctx.memory, output, count, &result)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_number_format_ex(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    flags: u32,
    value: u64,
    format: u64,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| {
        number_result(
            ctx,
            locale_at(ctx.memory, address)?,
            flags,
            value,
            format,
            output,
            count,
            false,
        )
    })();
    finish(ctx, result, 0)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_number_format_w(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    flags: u32,
    value: u64,
    format: u64,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| {
        number_result(
            ctx,
            by_lcid(lcid)?,
            flags,
            value,
            format,
            output,
            count,
            false,
        )
    })();
    finish(ctx, result, 0)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_currency_format_ex(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    flags: u32,
    value: u64,
    format: u64,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| {
        number_result(
            ctx,
            locale_at(ctx.memory, address)?,
            flags,
            value,
            format,
            output,
            count,
            true,
        )
    })();
    finish(ctx, result, 0)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_currency_format_w(
    ctx: &mut ServiceContext<'_>,
    lcid: u32,
    flags: u32,
    value: u64,
    format: u64,
    output: u64,
    count: i32,
) -> Outcome<i32> {
    let result = (|| {
        number_result(
            ctx,
            by_lcid(lcid)?,
            flags,
            value,
            format,
            output,
            count,
            true,
        )
    })();
    finish(ctx, result, 0)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn get_calendar_info_ex(
    ctx: &mut ServiceContext<'_>,
    address: u64,
    calendar: u32,
    reserved: u64,
    kind: u32,
    output: u64,
    count: i32,
    value: u64,
) -> Outcome<i32> {
    let result = (|| {
        // The catalogue uses a Gregorian calendar. CAL_GREGORIAN=1.
        if reserved != 0 || calendar != 1 {
            return Err(INVALID_PARAMETER);
        }
        let loc = locale_at(ctx.memory, address)?;
        use locale::LocaleValue::{Number, Text};
        let field = kind & !(RETURN_NUMBER | NO_USER_OVERRIDE | USE_CP_ACP);
        let data = match field {
            1 => Number(1),
            2 => Text("Gregorian Calendar"),
            3 => Number(0),
            4 => Text("A.D."),
            5 => Text(loc.short_date),
            6 => Text(loc.long_date),
            7..=13 => Text(
                loc.day_name((field - 7) as usize, false)
                    .ok_or(INVALID_PARAMETER)?,
            ),
            14..=20 => Text(
                loc.day_name((field - 14) as usize, true)
                    .ok_or(INVALID_PARAMETER)?,
            ),
            21..=32 => Text(
                loc.month_name((field - 21) as usize, false)
                    .ok_or(INVALID_PARAMETER)?,
            ),
            34..=45 => Text(
                loc.month_name((field - 34) as usize, true)
                    .ok_or(INVALID_PARAMETER)?,
            ),
            33 | 46 => Text(""),
            0x30 => Number(2029),
            _ => return Err(INVALID_PARAMETER),
        };
        if kind & RETURN_NUMBER != 0 {
            let Number(n) = data else {
                return Err(INVALID_PARAMETER);
            };
            if output != 0 || count != 0 || value == 0 {
                return Err(INVALID_PARAMETER);
            }
            ctx.memory.write_u32(value, n).map_err(|_| NOACCESS)?;
            return Ok(2);
        }
        if value != 0 {
            return Err(INVALID_PARAMETER);
        }
        let mut text = match data {
            Number(n) => n.to_string(),
            Text(s) => s.to_owned(),
        };
        text.push('\0');
        write_wide(ctx.memory, output, count, &text)
    })();
    finish(ctx, result, 0)
}

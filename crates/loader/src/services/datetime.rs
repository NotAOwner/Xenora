// SPDX-License-Identifier: GPL-3.0-or-later
//! Gregorian date and time formatting through the guest import table.
//!
//! The locale catalogue supplies short/long date and time pictures, regional
//! day/month names and time markers. A null SYSTEMTIME pointer means the
//! current local time from the injected clock and session-local time zone.
//!
//! The public Win32 picture syntax is described in *Day, Month, Year, and Era
//! Format Pictures*. This model supports Gregorian pictures; alternate
//! calendars, era fields, right-to-left layout and the year/month and month/day
//! candidate flags are refused with ERROR_INVALID_PARAMETER.
//!
//! A bad picture is not an error, as documented: an out-of-range repetition is
//! clamped (`y` behaves as `yy`, `yyy` as `yyyy`, more than four `d` or `M`
//! pictures as `dddd` or `MMMM`, more than two time pictures as two) and a
//! character that is not a picture is copied literally. A backslash escapes the
//! next unit; that escape is a Xenora extension the existing bounded model
//! already carried, not part of the public picture grammar.
//!
//! Results are guest formatting behaviour under this bounded model, not a claim
//! about Xbox or Microsoft binary parity.

use crate::cpu::ExitReason;
use crate::services::ServicesState;
use xenora_nls::locale::Locale;

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_FLAGS: u32 = 1004;

const LOCALE_NOUSEROVERRIDE: u32 = 0x8000_0000;
const DATE_SHORTDATE: u32 = 0x0000_0001;
const DATE_LONGDATE: u32 = 0x0000_0002;
const DATE_USE_ALT_CALENDAR: u32 = 0x0000_0004;
const DATE_YEARMONTH: u32 = 0x0000_0008;
const DATE_LTRREADING: u32 = 0x0000_0010;
const DATE_RTLREADING: u32 = 0x0000_0020;
const DATE_AUTOLAYOUT: u32 = 0x0000_0040;
const DATE_MONTHDAY: u32 = 0x0000_0080;
const TIME_NOMINUTESORSECONDS: u32 = 0x0000_0001;
const TIME_NOSECONDS: u32 = 0x0000_0002;
const TIME_NOTIMEMARKER: u32 = 0x0000_0004;
const TIME_FORCE24HOURFORMAT: u32 = 0x0000_0008;

const DATE_KNOWN_FLAGS: u32 = LOCALE_NOUSEROVERRIDE
    | DATE_SHORTDATE
    | DATE_LONGDATE
    | DATE_USE_ALT_CALENDAR
    | DATE_YEARMONTH
    | DATE_LTRREADING
    | DATE_RTLREADING
    | DATE_AUTOLAYOUT
    | DATE_MONTHDAY;
const DATE_FORMAT_SELECTORS: u32 = DATE_SHORTDATE | DATE_LONGDATE | DATE_YEARMONTH | DATE_MONTHDAY;
const TIME_KNOWN_FLAGS: u32 = LOCALE_NOUSEROVERRIDE
    | TIME_NOMINUTESORSECONDS
    | TIME_NOSECONDS
    | TIME_NOTIMEMARKER
    | TIME_FORCE24HOURFORMAT;

/// The earliest date the public `GetDateFormatEx` remarks support.
const EARLIEST_YEAR: u16 = 1601;
/// Gregorian pictures use four year digits, so years past 9999 are
/// outside the modelled range.
const LATEST_YEAR: u16 = 9999;

const QUOTE: u16 = b'\'' as u16;
const BACKSLASH: u16 = b'\\' as u16;

/// A little-endian `SYSTEMTIME`: year, month, day of week, day, hour, minute,
/// second and millisecond.
type SystemTime = [u16; 8];

/// A picture can ask for an unmodelled era or missing locale metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PictureError {
    UnmodelledEra,
    MissingLocaleName,
}

/// Why the flags of a call are refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlagRefusal {
    /// `ERROR_INVALID_FLAGS`: the bits are unknown or contradict each other.
    Invalid,
    /// `ERROR_INVALID_PARAMETER`: the request needs data this model does not
    /// carry.
    Unsupported,
}

fn refusal_code(refusal: FlagRefusal) -> u32 {
    match refusal {
        FlagRefusal::Invalid => ERROR_INVALID_FLAGS,
        FlagRefusal::Unsupported => ERROR_INVALID_PARAMETER,
    }
}

fn read_time(memory: &crate::memory::GuestMemory, address: u64) -> Result<SystemTime, ExitReason> {
    let mut fields = [0u16; 8];
    for (index, field) in fields.iter_mut().enumerate() {
        let at = address
            .checked_add(index as u64 * 2)
            .ok_or(ExitReason::MemoryFault(
                crate::memory::MemoryError::Overflow,
            ))?;
        *field = memory.read_u16(at).map_err(ExitReason::MemoryFault)?;
    }
    Ok(fields)
}

/// Reads a NUL-terminated optional picture; an empty result selects the locale default.
fn read_wide(memory: &crate::memory::GuestMemory, address: u64) -> Result<Vec<u16>, ExitReason> {
    if address == 0 {
        return Ok(Vec::new());
    }
    let mut units = Vec::new();
    for index in 0..256u64 {
        let at = address
            .checked_add(index * 2)
            .ok_or(ExitReason::MemoryFault(
                crate::memory::MemoryError::Overflow,
            ))?;
        let unit = memory.read_u16(at).map_err(ExitReason::MemoryFault)?;
        if unit == 0 {
            return Ok(units);
        }
        units.push(unit);
    }
    Err(ExitReason::MemoryFault(
        crate::memory::MemoryError::UnmappedAddress(address),
    ))
}

/// The current local time from the injected guest clock and session time zone.
fn current_time(state: &ServicesState) -> Option<SystemTime> {
    super::nls_timezone::current_local_time(state)
}

fn is_leap_year(year: u16) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_in_month(year: u16, month: u16) -> u16 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn date_is_valid(fields: SystemTime) -> bool {
    let [year, month, _, day, ..] = fields;
    if !(EARLIEST_YEAR..=LATEST_YEAR).contains(&year) || !(1..=12).contains(&month) {
        return false;
    }
    (1..=days_in_month(year, month)).contains(&day)
}

/// The day-of-week number the date names, Sunday zero. The caller's
/// `wDayOfWeek` is ignored: the public remarks say an incorrect day of week is
/// corrected and reported as no error.
fn weekday(fields: SystemTime) -> usize {
    let [year, month, _, day, ..] = fields;
    // Days since 1970-01-01, which was a Thursday.
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    (days + 4).rem_euclid(7) as usize
}

fn time_is_valid(fields: SystemTime) -> bool {
    let [_, _, _, _, hour, minute, second, millis] = fields;
    hour <= 23 && minute <= 59 && second <= 59 && millis <= 999
}

fn push_text(output: &mut Vec<u16>, text: &str) {
    output.extend(text.encode_utf16());
}

fn push_number(output: &mut Vec<u16>, value: u16, width: usize) {
    let digits = value.to_string();
    let padding = width.saturating_sub(digits.len());
    output.extend(std::iter::repeat_n(u16::from(b'0'), padding));
    output.extend(digits.bytes().map(u16::from));
}

/// Whether `letter` is a picture field of this kind. Every other character is
/// copied literally.
fn is_picture_field(kind: PictureKind, letter: u8) -> bool {
    match kind {
        PictureKind::Date => matches!(letter, b'y' | b'M' | b'd' | b'g'),
        PictureKind::Time => matches!(letter, b'h' | b'H' | b'm' | b's' | b't'),
    }
}

#[derive(Clone, Copy)]
enum PictureKind {
    Date,
    Time,
}

/// Appends one date picture.
///
/// The repetition rules are the public `GetDateFormatEx` remarks: `y` is read
/// as `yy`, `yyy` as `yyyy`, and more than four day or month pictures as
/// `dddd` or `MMMM`.
fn push_date_field(
    output: &mut Vec<u16>,
    field: u8,
    count: usize,
    fields: SystemTime,
    locale: &Locale,
) -> Result<(), PictureError> {
    let [year, month, _, day, ..] = fields;
    match field {
        b'y' => match count {
            1 | 2 => push_number(output, year % 100, 2),
            _ => push_number(output, year, 4),
        },
        b'M' => match count {
            1 => push_number(output, month, 1),
            2 => push_number(output, month, 2),
            _ => push_text(
                output,
                locale
                    .month_name(usize::from(month - 1), count == 3)
                    .ok_or(PictureError::MissingLocaleName)?,
            ),
        },
        b'd' => match count {
            1 => push_number(output, day, 1),
            2 => push_number(output, day, 2),
            _ => push_text(
                output,
                locale
                    .day_name((weekday(fields) + 6) % 7, count == 3)
                    .ok_or(PictureError::MissingLocaleName)?,
            ),
        },
        _ => return Err(PictureError::UnmodelledEra),
    }
    Ok(())
}

/// Appends one time picture. The public `GetTimeFormatEx` remarks clamp a
/// repetition of more than two to two.
fn push_time_field(
    output: &mut Vec<u16>,
    field: u8,
    count: usize,
    fields: SystemTime,
    locale: &Locale,
) {
    let [_, _, _, _, hour, minute, second, _] = fields;
    let count = count.clamp(1, 2);
    match field {
        b'H' => push_number(output, hour, count),
        b'h' => {
            let value = match hour % 12 {
                0 => 12,
                value => value,
            };
            push_number(output, value, count);
        }
        b'm' => push_number(output, minute, count),
        b's' => push_number(output, second, count),
        b't' => {
            let marker = if hour < 12 { locale.am } else { locale.pm };
            if count == 1 {
                if let Some(first) = marker.chars().next() {
                    output.extend(first.encode_utf16(&mut [0; 2]).iter().copied());
                }
            } else {
                push_text(output, marker);
            }
        }
        _ => {}
    }
}

/// Walks a format picture. Repeated field letters set the field width; single
/// quotes quote a literal, `''` is one quote and a backslash escapes the next
/// character. A character that is not a picture of this kind is copied
/// literally, which is the documented best-effort reading of a bad picture.
fn render(
    picture: &[u16],
    kind: PictureKind,
    fields: SystemTime,
    locale: &Locale,
) -> Result<Vec<u16>, PictureError> {
    let mut output = Vec::new();
    let mut index = 0;
    while index < picture.len() {
        let unit = picture[index];
        match unit {
            QUOTE => {
                index += 1;
                loop {
                    if index >= picture.len() {
                        // An unterminated quotation has no documented
                        // best-effort form; treat the rest as quoted so no
                        // invented closing quote appears.
                        return Ok(output);
                    }
                    if picture[index] == QUOTE {
                        if picture.get(index + 1) == Some(&QUOTE) {
                            output.push(QUOTE);
                            index += 2;
                            continue;
                        }
                        index += 1;
                        break;
                    }
                    output.push(picture[index]);
                    index += 1;
                }
            }
            BACKSLASH => {
                index += 1;
                if index >= picture.len() {
                    return Ok(output);
                }
                output.push(picture[index]);
                index += 1;
            }
            _ if unit <= u16::from(u8::MAX) && is_picture_field(kind, unit as u8) => {
                let letter = unit as u8;
                let start = index;
                while picture.get(index) == Some(&unit) {
                    index += 1;
                }
                let count = index - start;
                match kind {
                    PictureKind::Date => {
                        push_date_field(&mut output, letter, count, fields, locale)?
                    }
                    PictureKind::Time => {
                        push_time_field(&mut output, letter, count, fields, locale)
                    }
                }
            }
            _ => {
                output.push(unit);
                index += 1;
            }
        }
    }
    Ok(output)
}

/// The default date picture a flag set selects. Only the short and long
/// candidates are modelled; the other two selectors and the alternate calendar
/// are refused with `ERROR_INVALID_PARAMETER`.
fn validate_date_flags(flags: u32) -> Result<(), FlagRefusal> {
    if flags & !DATE_KNOWN_FLAGS != 0 {
        return Err(FlagRefusal::Invalid);
    }
    if (flags & DATE_FORMAT_SELECTORS).count_ones() > 1 {
        return Err(FlagRefusal::Invalid);
    }
    if flags & (DATE_LTRREADING | DATE_RTLREADING) == (DATE_LTRREADING | DATE_RTLREADING) {
        return Err(FlagRefusal::Invalid);
    }
    if flags & DATE_AUTOLAYOUT != 0 && flags & (DATE_LTRREADING | DATE_RTLREADING) != 0 {
        return Err(FlagRefusal::Invalid);
    }
    if flags & (DATE_USE_ALT_CALENDAR | DATE_RTLREADING | DATE_YEARMONTH | DATE_MONTHDAY) != 0 {
        return Err(FlagRefusal::Unsupported);
    }
    Ok(())
}

/// The locale profiles all use a colon-separated clock with an optional
/// prefix or suffix marker. Retain the catalogue's hour picture and marker
/// position while applying the omission and force-24-hour flags.
fn time_picture(flags: u32, locale: &Locale) -> String {
    let force24 = flags & TIME_FORCE24HOURFORMAT != 0;
    let marker = !force24 && flags & TIME_NOTIMEMARKER == 0 && locale.time_format.contains("tt");
    let mut picture = String::new();
    let prefix = locale.time_format.starts_with("tt");
    if marker && prefix {
        picture.push_str("tt ");
    }
    let hour = if force24 || locale.time_format.contains("HH") {
        "HH"
    } else if locale.time_format.contains('H') {
        "H"
    } else if locale.time_format.contains("hh") {
        "hh"
    } else {
        "h"
    };
    picture.push_str(hour);
    if flags & TIME_NOMINUTESORSECONDS == 0 {
        picture.push_str(":mm");
        if flags & TIME_NOSECONDS == 0 {
            picture.push_str(":ss");
        }
    }
    if marker && !prefix {
        picture.push_str(" tt");
    }
    picture
}

/// Writes a formatted string and answers the documented count, which includes
/// the terminating null. A capacity of zero is a length query and leaves the
/// buffer untouched; a null buffer with a nonzero capacity is the documented
/// `ERROR_INSUFFICIENT_BUFFER` failure.
fn write_result(
    state: &ServicesState,
    teb: u64,
    memory: &mut crate::memory::GuestMemory,
    buffer: u64,
    capacity: u32,
    text: Vec<u16>,
) -> Result<u32, ExitReason> {
    let required = text.len() + 1;
    let required = u32::try_from(required)
        .map_err(|_| ExitReason::MemoryFault(crate::memory::MemoryError::Overflow))?;
    if capacity == 0 {
        return Ok(required);
    }
    if buffer == 0 || (capacity as usize) < required as usize {
        return state.fail(teb, ERROR_INSUFFICIENT_BUFFER, 0);
    }
    let bytes: Vec<u8> = text
        .into_iter()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    // A single guest-memory write resolves the entire range and its page
    // budget before publishing bytes, preserving atomicity across regions.
    memory
        .write_bytes(buffer, &bytes)
        .map_err(ExitReason::MemoryFault)?;
    Ok(required)
}

/// `GetDateFormatEx`: the date in the caller's picture or the selected locale
/// candidate, UTF-16, returning the required length in units including the
/// terminator whether or not the buffer holds it.
#[allow(clippy::too_many_arguments)] // mirrors the seven-argument Win32 picture-format contract
pub(super) fn get_date_format_ex(
    state: &ServicesState,
    memory: &mut crate::memory::GuestMemory,
    teb: u64,
    locale: u64,
    flags: u32,
    time: u64,
    picture: u64,
    buffer: u64,
    capacity: u32,
    calendar: u64,
) -> Result<u32, ExitReason> {
    // `lpCalendar` is reserved and documented as "must set to NULL".
    if calendar != 0 {
        return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
    }
    if capacity > i32::MAX as u32 {
        // A negative `int cchDate` cannot be a buffer size.
        return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
    }
    // `dwFlags` describes options for the locale default picture: the public
    // page says they "can be set if lpFormat is set to NULL". A custom picture
    // therefore owns the layout and the flags only select the default that is
    // not used; no failure is invented for that combination.
    if let Err(refusal) = validate_date_flags(flags) {
        return state.fail(teb, refusal_code(refusal), 0);
    }
    let locale = match super::nls::locale_at(memory, locale) {
        Ok(locale) => locale,
        Err(code) => return state.fail(teb, code, 0),
    };
    let selected = if flags & DATE_LONGDATE != 0 {
        locale.long_date
    } else {
        locale.short_date
    };
    let fields = if time == 0 {
        let Some(fields) = current_time(state) else {
            return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
        };
        fields
    } else {
        read_time(memory, time)?
    };
    if !date_is_valid(fields) {
        return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
    }
    let picture = read_wide(memory, picture)?;
    let default: Vec<u16> = selected.encode_utf16().collect();
    let picture = if picture.is_empty() {
        &default[..]
    } else {
        &picture[..]
    };
    let text = match render(picture, PictureKind::Date, fields, locale) {
        Ok(text) => text,
        Err(_) => return state.fail(teb, ERROR_INVALID_PARAMETER, 0),
    };
    write_result(state, teb, memory, buffer, capacity, text)
}

/// `GetTimeFormatEx`: the same contract for the time of day, with the seconds,
/// minutes, marker and 24-hour flags shaping the default picture exactly as
/// documented.
#[allow(clippy::too_many_arguments)]
pub(super) fn get_time_format_ex(
    state: &ServicesState,
    memory: &mut crate::memory::GuestMemory,
    teb: u64,
    locale: u64,
    flags: u32,
    time: u64,
    picture: u64,
    buffer: u64,
    capacity: u32,
) -> Result<u32, ExitReason> {
    if capacity > i32::MAX as u32 {
        return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
    }
    // As for the date form, `dwFlags` selects the locale default picture that
    // a custom picture replaces, so it never fails that combination.
    if flags & !TIME_KNOWN_FLAGS != 0 {
        return state.fail(teb, ERROR_INVALID_FLAGS, 0);
    }
    let locale = match super::nls::locale_at(memory, locale) {
        Ok(locale) => locale,
        Err(code) => return state.fail(teb, code, 0),
    };
    let selected = time_picture(flags, locale);
    let fields = if time == 0 {
        let Some(fields) = current_time(state) else {
            return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
        };
        fields
    } else {
        read_time(memory, time)?
    };
    if !time_is_valid(fields) {
        return state.fail(teb, ERROR_INVALID_PARAMETER, 0);
    }
    let picture = read_wide(memory, picture)?;
    let default: Vec<u16> = selected.encode_utf16().collect();
    let picture = if picture.is_empty() {
        &default[..]
    } else {
        &picture[..]
    };
    let text = match render(picture, PictureKind::Time, fields, locale) {
        Ok(text) => text,
        Err(_) => return state.fail(teb, ERROR_INVALID_PARAMETER, 0),
    };
    write_result(state, teb, memory, buffer, capacity, text)
}

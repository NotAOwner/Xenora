// SPDX-License-Identifier: GPL-3.0-or-later

//! Guest-local timezone APIs backed by the deterministic NLS calendar model.
//! All structure fields are marshalled explicitly in little-endian wire order.

use crate::{ExitReason, memory::GuestMemory, runtime::ServiceContext, services::ServicesState};
use xenora_nls::timezone::{self, SystemTime, ZoneRule};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_NOACCESS: u32 = 998;
const ERROR_INVALID_TIME: u32 = 1901;
const TIME_ZONE_ID_INVALID: u32 = u32::MAX;
const TIME_ZONE_ID_UNKNOWN: u32 = 0;
const TIME_ZONE_ID_STANDARD: u32 = 1;
const TIME_ZONE_ID_DAYLIGHT: u32 = 2;

const TZI_SIZE: usize = 172;
const DYNAMIC_SIZE: usize = 432;

type Outcome<T> = Result<T, ExitReason>;

#[derive(Clone, Debug)]
pub(crate) enum SessionZone {
    Named(String),
    Fixed { rule: ZoneRule, key: String },
}

impl Default for SessionZone {
    fn default() -> Self {
        Self::Named("UTC".into())
    }
}

impl SessionZone {
    fn rule(&self, year: u16) -> Result<ZoneRule, xenora_nls::NlsError> {
        match self {
            Self::Named(key) => timezone::zone_for_year(key, year),
            Self::Fixed { rule, .. } => Ok(rule.clone()),
        }
    }

    fn key(&self) -> &str {
        match self {
            Self::Named(key) | Self::Fixed { key, .. } => key,
        }
    }

    fn utc_to_local(&self, utc: SystemTime) -> Result<SystemTime, xenora_nls::NlsError> {
        match self {
            Self::Named(key) => timezone::utc_to_local_named(utc, key),
            Self::Fixed { rule, .. } => timezone::utc_to_local(utc, rule),
        }
    }

    fn local_to_utc(
        &self,
        local: SystemTime,
        dynamic: bool,
    ) -> Result<SystemTime, xenora_nls::NlsError> {
        match self {
            Self::Named(key) if dynamic => timezone::local_to_utc_named(local, key),
            _ => {
                let rule = self.rule(local[0])?;
                if dynamic {
                    timezone::local_to_utc_ex(local, &rule)
                } else {
                    timezone::local_to_utc(local, &rule)
                }
            }
        }
    }
}

fn map_error(error: xenora_nls::NlsError) -> u32 {
    if error == xenora_nls::NlsError::InvalidTime {
        ERROR_INVALID_TIME
    } else {
        ERROR_INVALID_PARAMETER
    }
}

fn read<const N: usize>(memory: &GuestMemory, address: u64) -> Result<[u8; N], u32> {
    if address == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut bytes = [0; N];
    memory
        .read_bytes(address, &mut bytes)
        .map_err(|_| ERROR_NOACCESS)?;
    Ok(bytes)
}

fn write(memory: &mut GuestMemory, address: u64, bytes: &[u8]) -> Result<(), u32> {
    if address == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    memory
        .check_write(address, bytes.len())
        .map_err(|_| ERROR_NOACCESS)?;
    memory
        .write_bytes(address, bytes)
        .map_err(|_| ERROR_NOACCESS)
}

fn read_time(bytes: &[u8]) -> SystemTime {
    let mut fields = [0; 8];
    for (field, chunk) in fields.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *field = u16::from_le_bytes(*chunk);
    }
    fields
}

fn write_time(time: SystemTime) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (chunk, field) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(time) {
        chunk.copy_from_slice(&field.to_le_bytes());
    }
    bytes
}

fn read_name(bytes: &[u8]) -> Result<String, u32> {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .ok_or(ERROR_INVALID_PARAMETER)?;
    String::from_utf16(&units[..end]).map_err(|_| ERROR_INVALID_PARAMETER)
}

fn write_name(bytes: &mut [u8], name: &str) -> Result<(), u32> {
    let length = name.encode_utf16().count();
    if length >= bytes.len() / 2 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    bytes.fill(0);
    for (chunk, field) in bytes
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(name.encode_utf16())
    {
        chunk.copy_from_slice(&field.to_le_bytes());
    }
    Ok(())
}

fn read_rule(bytes: &[u8]) -> Result<ZoneRule, u32> {
    let long = |offset| {
        let mut value = [0; 4];
        value.copy_from_slice(&bytes[offset..offset + 4]);
        i32::from_le_bytes(value)
    };
    let rule = ZoneRule {
        bias: long(0),
        standard_name: read_name(&bytes[4..68])?,
        standard_date: read_time(&bytes[68..84]),
        standard_bias: long(84),
        daylight_name: read_name(&bytes[88..152])?,
        daylight_date: read_time(&bytes[152..168]),
        daylight_bias: long(168),
    };
    timezone::validate_rule(&rule).map_err(map_error)?;
    Ok(rule)
}

fn write_rule(rule: &ZoneRule) -> Result<[u8; TZI_SIZE], u32> {
    let mut bytes = [0; TZI_SIZE];
    bytes[0..4].copy_from_slice(&rule.bias.to_le_bytes());
    write_name(&mut bytes[4..68], &rule.standard_name)?;
    bytes[68..84].copy_from_slice(&write_time(rule.standard_date));
    bytes[84..88].copy_from_slice(&rule.standard_bias.to_le_bytes());
    write_name(&mut bytes[88..152], &rule.daylight_name)?;
    bytes[152..168].copy_from_slice(&write_time(rule.daylight_date));
    bytes[168..172].copy_from_slice(&rule.daylight_bias.to_le_bytes());
    Ok(bytes)
}

fn read_dynamic(bytes: &[u8; DYNAMIC_SIZE]) -> Result<SessionZone, u32> {
    let key = read_name(&bytes[TZI_SIZE..428])?;
    let disabled = bytes[428] != 0;
    let rule = read_rule(&bytes[..TZI_SIZE])?;
    let known = timezone::ZONES
        .iter()
        .find(|name| name.eq_ignore_ascii_case(&key));
    if disabled {
        // Public Windows structure semantics: disabling dynamic rules fixes
        // the supplied transitions. Zero months disable seasonal changes.
        if !key.is_empty() && known.is_none() {
            return Err(ERROR_INVALID_PARAMETER);
        }
        Ok(SessionZone::Fixed { rule, key })
    } else {
        let name = known.ok_or(ERROR_INVALID_PARAMETER)?;
        Ok(SessionZone::Named((*name).into()))
    }
}

fn write_dynamic(zone: &SessionZone, rule: &ZoneRule) -> Result<[u8; DYNAMIC_SIZE], u32> {
    let mut bytes = [0; DYNAMIC_SIZE];
    bytes[..TZI_SIZE].copy_from_slice(&write_rule(rule)?);
    write_name(&mut bytes[TZI_SIZE..428], zone.key())?;
    bytes[428] = u8::from(matches!(zone, SessionZone::Fixed { .. }));
    Ok(bytes)
}

fn session(state: &ServicesState) -> SessionZone {
    state.nls_timezone.lock().expect("timezone state").clone()
}

fn current_utc(state: &ServicesState) -> Option<SystemTime> {
    super::sysinfo::filetime_to_system_time(state.clock.now_filetime()).map(|time| time.fields())
}

pub(super) fn current_local_time(state: &ServicesState) -> Option<SystemTime> {
    let utc = current_utc(state)?;
    let zone = session(state);
    if matches!(&zone, SessionZone::Named(key) if key == "UTC") {
        // Preserve the full FILETIME range of the original UTC guest clock.
        return Some(utc);
    }
    zone.utc_to_local(utc).ok()
}

fn current_rule(state: &ServicesState, zone: &SessionZone) -> Result<(ZoneRule, u32), u32> {
    let utc = current_utc(state).ok_or(ERROR_INVALID_TIME)?;
    let local = zone.utc_to_local(utc).map_err(map_error)?;
    let rule = zone.rule(local[0]).map_err(map_error)?;
    let status = if rule.standard_date[1] == 0 {
        TIME_ZONE_ID_UNKNOWN
    } else if timezone::daylight_at_utc(utc, &rule).map_err(map_error)? {
        TIME_ZONE_ID_DAYLIGHT
    } else {
        TIME_ZONE_ID_STANDARD
    };
    Ok((rule, status))
}

pub(crate) fn get_time_zone_information(
    context: &mut ServiceContext<'_>,
    out: u64,
) -> Outcome<u32> {
    let result = (|| {
        let (rule, status) = current_rule(context.state, &session(context.state))?;
        write(context.memory, out, &write_rule(&rule)?)?;
        Ok(status)
    })();
    match result {
        Ok(status) => Ok(status),
        Err(error) => context.state.fail(context.teb, error, TIME_ZONE_ID_INVALID),
    }
}

pub(crate) fn get_dynamic_time_zone_information(
    context: &mut ServiceContext<'_>,
    out: u64,
) -> Outcome<u32> {
    let result = (|| {
        let zone = session(context.state);
        let (rule, status) = current_rule(context.state, &zone)?;
        write(context.memory, out, &write_dynamic(&zone, &rule)?)?;
        Ok(status)
    })();
    match result {
        Ok(status) => Ok(status),
        Err(error) => context.state.fail(context.teb, error, TIME_ZONE_ID_INVALID),
    }
}

pub(crate) fn set_time_zone_information(
    context: &mut ServiceContext<'_>,
    input: u64,
) -> Outcome<bool> {
    let result = (|| {
        let bytes = read::<TZI_SIZE>(context.memory, input)?;
        let rule = read_rule(&bytes)?;
        Ok(SessionZone::Fixed {
            rule,
            key: String::new(),
        })
    })();
    set_session(context, result)
}

pub(crate) fn set_dynamic_time_zone_information(
    context: &mut ServiceContext<'_>,
    input: u64,
) -> Outcome<bool> {
    let result = read::<DYNAMIC_SIZE>(context.memory, input).and_then(|bytes| read_dynamic(&bytes));
    set_session(context, result)
}

fn set_session(context: &ServiceContext<'_>, zone: Result<SessionZone, u32>) -> Outcome<bool> {
    match zone {
        Ok(zone) => {
            // The input adapter already validated the rule or catalogue key.
            // A valid session choice is independent of the clock's coverage.
            *context.state.nls_timezone.lock().expect("timezone state") = zone;
            Ok(true)
        }
        Err(error) => context.state.fail(context.teb, error, false),
    }
}

pub(crate) fn enum_dynamic_time_zone_information(
    context: &mut ServiceContext<'_>,
    index: u32,
    out: u64,
) -> Outcome<u32> {
    // EnumDynamicTimeZoneInformation returns the error code directly.
    let result = (|| {
        let key = timezone::ZONES
            .get(index as usize)
            .ok_or(ERROR_NO_MORE_ITEMS)?;
        let zone = SessionZone::Named((*key).into());
        // Enumeration exposes the supported catalogue even if the injected
        // clock predates its seasonal history or extends beyond its last year.
        // Conversions and per-year requests still reject unsupported years.
        let year = current_utc(context.state).ok_or(ERROR_INVALID_TIME)?[0].clamp(1999, 2035);
        let rule = zone.rule(year).map_err(map_error)?;
        write(context.memory, out, &write_dynamic(&zone, &rule)?)
    })();
    Ok(result.err().unwrap_or(0))
}

fn zone_argument(
    context: &ServiceContext<'_>,
    address: u64,
    dynamic: bool,
) -> Result<SessionZone, u32> {
    if address == 0 {
        return Ok(session(context.state));
    }
    if dynamic {
        read_dynamic(&read::<DYNAMIC_SIZE>(context.memory, address)?)
    } else {
        let bytes = read::<TZI_SIZE>(context.memory, address)?;
        Ok(SessionZone::Fixed {
            rule: read_rule(&bytes)?,
            key: String::new(),
        })
    }
}

pub(crate) fn get_time_zone_information_for_year(
    context: &mut ServiceContext<'_>,
    year: u32,
    zone: u64,
    out: u64,
) -> Outcome<bool> {
    let result = (|| {
        // The Win64 ABI defines only the low 16 bits of USHORT.
        let year = year as u16;
        if !(1601..=9999).contains(&year) {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let zone = zone_argument(context, zone, true)?;
        let rule = zone.rule(year).map_err(map_error)?;
        write(context.memory, out, &write_rule(&rule)?)
    })();
    bool_result(context, result)
}

fn bool_result(context: &ServiceContext<'_>, result: Result<(), u32>) -> Outcome<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(error) => context.state.fail(context.teb, error, false),
    }
}

fn convert(
    context: &mut ServiceContext<'_>,
    zone: u64,
    input: u64,
    out: u64,
    dynamic: bool,
    to_local: bool,
) -> Outcome<bool> {
    let result = (|| {
        let zone = zone_argument(context, zone, dynamic)?;
        let input = read_time(&read::<16>(context.memory, input)?);
        let output = if to_local {
            zone.utc_to_local(input)
        } else {
            zone.local_to_utc(input, dynamic)
        }
        .map_err(map_error)?;
        write(context.memory, out, &write_time(output))
    })();
    bool_result(context, result)
}

pub(crate) fn system_time_to_tz_specific_local_time(
    context: &mut ServiceContext<'_>,
    zone: u64,
    input: u64,
    out: u64,
) -> Outcome<bool> {
    convert(context, zone, input, out, false, true)
}

pub(crate) fn system_time_to_tz_specific_local_time_ex(
    context: &mut ServiceContext<'_>,
    zone: u64,
    input: u64,
    out: u64,
) -> Outcome<bool> {
    convert(context, zone, input, out, true, true)
}

pub(crate) fn tz_specific_local_time_to_system_time(
    context: &mut ServiceContext<'_>,
    zone: u64,
    input: u64,
    out: u64,
) -> Outcome<bool> {
    convert(context, zone, input, out, false, false)
}

pub(crate) fn tz_specific_local_time_to_system_time_ex(
    context: &mut ServiceContext<'_>,
    zone: u64,
    input: u64,
    out: u64,
) -> Outcome<bool> {
    convert(context, zone, input, out, true, false)
}

pub(crate) fn get_local_time(context: &mut ServiceContext<'_>, out: u64) -> Outcome<u64> {
    let Some(time) = current_local_time(context.state) else {
        return context.state.fail(context.teb, ERROR_INVALID_TIME, 0);
    };
    context
        .memory
        .write_bytes(out, &write_time(time))
        .map_err(ExitReason::MemoryFault)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timezone_wire_layout_roundtrips() {
        let rule = timezone::zone_for_year("Pacific Standard Time", 2024).unwrap();
        let bytes = write_rule(&rule).unwrap();
        assert_eq!(bytes.len(), 172);
        assert_eq!(&bytes[0..4], &480_i32.to_le_bytes());
        assert_eq!(read_time(&bytes[68..84]), [0, 11, 0, 1, 2, 0, 0, 0]);
        assert_eq!(read_time(&bytes[152..168]), [0, 3, 0, 2, 2, 0, 0, 0]);
        assert_eq!(&bytes[168..172], &(-60_i32).to_le_bytes());
        assert_eq!(read_rule(&bytes).unwrap(), rule);
        let zone = SessionZone::Named("Pacific Standard Time".into());
        let mut dynamic = write_dynamic(&zone, &rule).unwrap();
        assert_eq!(dynamic.len(), 432);
        assert_eq!(
            read_name(&dynamic[172..428]).unwrap(),
            "Pacific Standard Time"
        );
        assert_eq!(dynamic[428..], [0; 4]);
        assert_eq!(read_dynamic(&dynamic).unwrap().key(), zone.key());
        dynamic[428] = 1;
        let fixed = read_dynamic(&dynamic).unwrap();
        assert!(matches!(fixed, SessionZone::Fixed { .. }));
        assert_eq!(fixed.rule(2006).unwrap(), rule);
    }

    #[test]
    fn timezone_session_uses_historical_or_fixed_rules() {
        let zone = SessionZone::Named("Pacific Standard Time".into());
        let fixed = SessionZone::Fixed {
            rule: zone.rule(2024).unwrap(),
            key: zone.key().into(),
        };
        let utc = [2006, 3, 0, 12, 12, 0, 0, 0];
        assert_eq!(
            zone.utc_to_local(utc).unwrap(),
            [2006, 3, 0, 12, 4, 0, 0, 0]
        );
        assert_eq!(
            fixed.utc_to_local(utc).unwrap(),
            [2006, 3, 0, 12, 5, 0, 0, 0]
        );

        let skipped = [2024, 3, 0, 10, 2, 30, 0, 0];
        assert_eq!(
            zone.local_to_utc(skipped, false).unwrap(),
            [2024, 3, 0, 10, 9, 30, 0, 0]
        );
        assert_eq!(
            zone.local_to_utc(skipped, true).unwrap(),
            [2024, 3, 0, 10, 10, 30, 0, 0]
        );

        let repeated = [2024, 11, 0, 3, 1, 30, 0, 0];
        assert_eq!(
            zone.local_to_utc(repeated, false).unwrap(),
            [2024, 11, 0, 3, 8, 30, 0, 0]
        );
        assert_eq!(
            zone.local_to_utc(repeated, true).unwrap(),
            [2024, 11, 0, 3, 8, 30, 0, 0]
        );
    }

    #[test]
    fn timezone_wire_rejects_invalid_input() {
        let rule = timezone::zone_for_year("UTC", 2024).unwrap();
        let mut bytes = write_rule(&rule).unwrap();
        bytes[70..72].copy_from_slice(&3_u16.to_le_bytes());
        assert!(read_rule(&bytes).is_err()); // half of a DST rule
        let mut bytes = write_rule(&rule).unwrap();
        bytes[4..68].fill(b'A');
        assert!(read_rule(&bytes).is_err()); // unterminated WCHAR array
        let zone = SessionZone::Named("UTC".into());
        let mut dynamic = write_dynamic(&zone, &rule).unwrap();
        write_name(&mut dynamic[172..428], "Unknown zone").unwrap();
        assert!(read_dynamic(&dynamic).is_err());
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Normalization and IDN ABI adapters. See the public winnls.h contracts.
use super::nls::{self, GuestResult};
use crate::{cpu::ExitReason, runtime::ServiceContext};
use xenora_nls::{
    idna,
    normalization::{self, Form},
};

fn form(value: u32) -> GuestResult<Form> {
    match value {
        1 => Ok(Form::Nfc),
        2 => Ok(Form::Nfd),
        5 => Ok(Form::Nfkc),
        6 => Ok(Form::Nfkd),
        _ => Err(nls::INVALID_PARAMETER),
    }
}

// The documented NormalizeString failure returns the negative index of the
// malformed UTF-16 unit. Index zero has the ordinary failure value zero.
fn invalid_index(units: &[u16]) -> Option<usize> {
    let mut at = 0;
    while at < units.len() {
        match units[at] {
            0xd800..=0xdbff => {
                if !units
                    .get(at + 1)
                    .is_some_and(|u| (0xdc00..=0xdfff).contains(u))
                {
                    return Some(at);
                }
                at += 2;
            }
            0xdc00..=0xdfff => return Some(at),
            _ => at += 1,
        }
    }
    None
}

pub(crate) fn normalize_string(
    ctx: &mut ServiceContext<'_>,
    form_value: u32,
    source: u64,
    count: i32,
    destination: u64,
    dest_count: i32,
) -> Result<i32, ExitReason> {
    let input = (|| {
        if count == 0 || dest_count < 0 {
            return Err(nls::INVALID_PARAMETER);
        }
        Ok((
            form(form_value)?,
            nls::wide_units(ctx.memory, source, count, true)?,
        ))
    })();
    let (form, units) = match input {
        Ok(input) => input,
        Err(code) => return ctx.state.fail(ctx.teb, code, 0),
    };
    if let Some(index) = invalid_index(&units) {
        return ctx
            .state
            .fail(ctx.teb, nls::INVALID_UNICODE, -(index as i32));
    }
    let result = (|| {
        let text = normalization::decode_utf16(&units).map_err(nls::error)?;
        normalization::normalize(&text, form).map_err(nls::error)
    })();
    let text = match result {
        Ok(text) => text,
        Err(code) => return ctx.state.fail(ctx.teb, code, 0),
    };
    let bytes = nls::utf16_bytes(&text);
    let required = (bytes.len() / 2) as i32;
    if dest_count != 0 && (dest_count < required || destination == 0) {
        return ctx.state.fail(ctx.teb, nls::INSUFFICIENT, -required);
    }
    let result = nls::write_bytes(ctx.memory, destination, dest_count, &bytes, 2);
    nls::finish(ctx, result, 0)
}

pub(crate) fn is_normalized_string(
    ctx: &mut ServiceContext<'_>,
    form_value: u32,
    source: u64,
    count: i32,
) -> Result<bool, ExitReason> {
    let result = (|| {
        if count == 0 {
            return Err(nls::INVALID_PARAMETER);
        }
        let text = nls::wide_text(ctx.memory, source, count, true)?;
        normalization::is_normalized(&text, form(form_value)?).map_err(nls::error)
    })();
    if result == Ok(false) {
        return ctx.state.fail(ctx.teb, 0, false);
    }
    nls::finish(ctx, result, false)
}

fn convert(
    ctx: &mut ServiceContext<'_>,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    dest_count: i32,
    codec: fn(&str, u32) -> Result<String, xenora_nls::NlsError>,
) -> Result<i32, ExitReason> {
    let result = (|| {
        if count == 0 || dest_count < 0 {
            return Err(nls::INVALID_PARAMETER);
        }
        let mut text = nls::wide_text(ctx.memory, source, count, true)?;
        let terminate = text.ends_with('\0');
        if terminate {
            text.pop();
        }
        if text.contains('\0') {
            return Err(123);
        }
        let mut text = codec(&text, flags).map_err(nls::error)?;
        if terminate {
            text.push('\0')
        }
        nls::write_wide(ctx.memory, destination, dest_count, &text)
    })();
    nls::finish(ctx, result, 0)
}

pub(crate) fn idn_to_ascii(
    ctx: &mut ServiceContext<'_>,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    dest_count: i32,
) -> Result<i32, ExitReason> {
    convert(
        ctx,
        flags,
        source,
        count,
        destination,
        dest_count,
        idna::to_ascii,
    )
}
pub(crate) fn idn_to_unicode(
    ctx: &mut ServiceContext<'_>,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    dest_count: i32,
) -> Result<i32, ExitReason> {
    convert(
        ctx,
        flags,
        source,
        count,
        destination,
        dest_count,
        idna::to_unicode,
    )
}
pub(crate) fn idn_to_nameprep_unicode(
    ctx: &mut ServiceContext<'_>,
    flags: u32,
    source: u64,
    count: i32,
    destination: u64,
    dest_count: i32,
) -> Result<i32, ExitReason> {
    convert(
        ctx,
        flags,
        source,
        count,
        destination,
        dest_count,
        idna::to_nameprep_unicode,
    )
}

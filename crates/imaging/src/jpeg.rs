// SPDX-License-Identifier: GPL-3.0-or-later
// Baseline sequential DCT, ITU-T T.81 (B.2, F.2, Annex A).
use crate::{Error, Image, checked_rgba_len, zeroed};

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

// round(16384 * cos((2*x+1)*u*pi/16) * C(u)/2); C(0)=1/sqrt(2).
const BASIS: [[i64; 8]; 8] = [
    [5793, 8035, 7568, 6811, 5793, 4551, 3135, 1598],
    [5793, 6811, 3135, -1598, -5793, -8035, -7568, -4551],
    [5793, 4551, -3135, -8035, -5793, 1598, 7568, 6811],
    [5793, 1598, -7568, -4551, 5793, 6811, -3135, -8035],
    [5793, -1598, -7568, 4551, 5793, -6811, -3135, 8035],
    [5793, -4551, -3135, 8035, -5793, -1598, 7568, -6811],
    [5793, -6811, 3135, 1598, -5793, 8035, -7568, 4551],
    [5793, -8035, 7568, -6811, 5793, -4551, 3135, -1598],
];

struct Cursor<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn byte(&mut self) -> Result<u8, Error> {
        let value = *self.data.get(self.position).ok_or(Error::Truncated)?;
        self.position += 1;
        Ok(value)
    }

    fn word(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes([self.byte()?, self.byte()?]))
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], Error> {
        let end = self.position.checked_add(len).ok_or(Error::Limit)?;
        let result = self.data.get(self.position..end).ok_or(Error::Truncated)?;
        self.position = end;
        Ok(result)
    }

    fn marker(&mut self) -> Result<u8, Error> {
        if self.byte()? != 0xff {
            return Err(Error::Invalid("JPEG marker prefix"));
        }
        loop {
            match self.byte()? {
                0xff => continue,
                0 => return Err(Error::Invalid("JPEG stuffed byte outside scan")),
                marker => return Ok(marker),
            }
        }
    }

    fn segment(&mut self) -> Result<Cursor<'a>, Error> {
        let len = self
            .word()?
            .checked_sub(2)
            .ok_or(Error::Invalid("JPEG segment length"))?;
        Ok(Cursor {
            data: self.take(usize::from(len))?,
            position: 0,
        })
    }

    fn done(&self) -> bool {
        self.position == self.data.len()
    }
}

struct Bits<'a, 'b> {
    cursor: &'a mut Cursor<'b>,
    value: u8,
    remaining: u8,
}

impl Bits<'_, '_> {
    fn bit(&mut self) -> Result<u16, Error> {
        if self.remaining == 0 {
            self.value = self.cursor.byte()?;
            if self.value == 0xff && self.cursor.byte()? != 0 {
                return Err(Error::Invalid("JPEG marker inside entropy code"));
            }
            self.remaining = 8;
        }
        self.remaining -= 1;
        Ok(u16::from((self.value >> self.remaining) & 1))
    }

    fn signed(&mut self, size: u8) -> Result<i32, Error> {
        if size == 0 {
            return Ok(0);
        }
        let mut value = 0;
        for _ in 0..size {
            value = (value << 1) | i32::from(self.bit()?);
        }
        if value < (1 << (size - 1)) {
            value -= (1 << size) - 1;
        }
        Ok(value)
    }

    fn align(&mut self) -> Result<(), Error> {
        let mask = ((1u16 << self.remaining) - 1) as u8;
        if self.value & mask != mask {
            return Err(Error::Invalid("JPEG entropy padding"));
        }
        self.remaining = 0;
        Ok(())
    }
}

struct Huffman {
    counts: [u8; 16],
    symbols: Vec<u8>,
}

impl Huffman {
    fn read(segment: &mut Cursor<'_>) -> Result<Self, Error> {
        let mut counts = [0; 16];
        counts.copy_from_slice(segment.take(16)?);
        let mut space = 1u32;
        for count in counts {
            space *= 2;
            // T.81 reserves the all-ones code for padding.
            if u32::from(count) >= space {
                return Err(Error::Invalid("JPEG Huffman tree"));
            }
            space -= u32::from(count);
        }
        let len: usize = counts.iter().map(|&count| usize::from(count)).sum();
        if len == 0 || len > 256 {
            return Err(Error::Invalid("JPEG Huffman symbol count"));
        }
        let symbols = segment.take(len)?.to_vec();
        Ok(Self { counts, symbols })
    }

    fn symbol(&self, bits: &mut Bits<'_, '_>) -> Result<u8, Error> {
        let mut code = 0u32;
        let mut first = 0u32;
        let mut offset = 0;
        for count in self.counts {
            code = (code << 1) | u32::from(bits.bit()?);
            let count = u32::from(count);
            if code >= first && code - first < count {
                return Ok(self.symbols[offset + (code - first) as usize]);
            }
            offset += count as usize;
            first = (first + count) << 1;
        }
        Err(Error::Invalid("JPEG Huffman code"))
    }
}

struct Component {
    id: u8,
    h: usize,
    v: usize,
    quant: usize,
    stride: usize,
    samples: Vec<u8>,
    predictor: i32,
    complete: bool,
}

struct Frame {
    width: u32,
    height: u32,
    h: usize,
    v: usize,
    components: Vec<Component>,
}

impl Frame {
    fn read(mut segment: Cursor<'_>) -> Result<Self, Error> {
        if segment.byte()? != 8 {
            return Err(Error::Unsupported("JPEG sample precision"));
        }
        let height = u32::from(segment.word()?);
        let width = u32::from(segment.word()?);
        checked_rgba_len(width, height)?;
        let count = segment.byte()?;
        if !matches!(count, 1 | 3) {
            return Err(Error::Unsupported("JPEG component count"));
        }
        let mut components = Vec::<Component>::new();
        for _ in 0..count {
            let id = segment.byte()?;
            let sampling = segment.byte()?;
            let h = usize::from(sampling >> 4);
            let v = usize::from(sampling & 15);
            let quant = usize::from(segment.byte()?);
            if quant > 3 || components.iter().any(|component| component.id == id) {
                return Err(Error::Invalid("JPEG frame component"));
            }
            if !matches!((h, v), (1, 1) | (2, 1) | (2, 2)) {
                return Err(Error::Unsupported("JPEG sampling factors"));
            }
            components.push(Component {
                id,
                h,
                v,
                quant,
                stride: 0,
                samples: Vec::new(),
                predictor: 0,
                complete: false,
            });
        }
        if !segment.done() {
            return Err(Error::Invalid("JPEG frame length"));
        }
        if components.len() == 3 && components.iter().map(|component| component.id).eq(*b"RGB") {
            return Err(Error::Unsupported("JPEG RGB color transform"));
        }
        if (count == 1 && (components[0].h, components[0].v) != (1, 1))
            || components
                .iter()
                .skip(1)
                .any(|component| (component.h, component.v) != (1, 1))
        {
            return Err(Error::Unsupported("JPEG sampling factors"));
        }
        let h = components[0].h;
        let v = components[0].v;
        let columns = (width as usize).div_ceil(8 * h);
        let rows = (height as usize).div_ceil(8 * v);
        for component in &mut components {
            component.stride = columns * component.h * 8;
            let sample_rows = rows * component.v * 8;
            // Bound padded planes as well as the output image.
            checked_rgba_len(component.stride as u32, sample_rows as u32)?;
            component.samples = zeroed(component.stride * sample_rows)?;
        }
        Ok(Self {
            width,
            height,
            h,
            v,
            components,
        })
    }

    fn image(self) -> Result<Image, Error> {
        if self.components.iter().any(|component| !component.complete) {
            return Err(Error::Invalid("JPEG incomplete scans"));
        }
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(checked_rgba_len(self.width, self.height)?)
            .map_err(|_| Error::Limit)?;
        for y in 0..self.height as usize {
            for x in 0..self.width as usize {
                let sample = |index: usize| {
                    let component = &self.components[index];
                    i32::from(
                        component.samples[(y * component.v / self.v) * component.stride
                            + x * component.h / self.h],
                    )
                };
                let luma = sample(0);
                let (red, green, blue) = if self.components.len() == 1 {
                    (luma, luma, luma)
                } else {
                    let cb = sample(1) - 128;
                    let cr = sample(2) - 128;
                    (
                        luma + ((91881 * cr + 32768) >> 16),
                        luma + ((-22554 * cb - 46802 * cr + 32768) >> 16),
                        luma + ((116130 * cb + 32768) >> 16),
                    )
                };
                rgba.extend([clamp(red), clamp(green), clamp(blue), 255]);
            }
        }
        Ok(Image {
            width: self.width,
            height: self.height,
            rgba,
        })
    }
}

fn clamp(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

fn idct(coefficients: &[i64; 64]) -> [u8; 64] {
    // Exact DC-only path avoids rounding of the scaled cosine at half-integers.
    if coefficients[1..].iter().all(|&value| value == 0) {
        return [clamp(((coefficients[0] + 4) >> 3) as i32 + 128); 64];
    }
    let mut horizontal = [[0i64; 8]; 8];
    for (v, row) in horizontal.iter_mut().enumerate() {
        for (x, value) in row.iter_mut().enumerate() {
            *value = coefficients[v * 8..v * 8 + 8]
                .iter()
                .zip(BASIS[x])
                .map(|(a, b)| a * b)
                .sum();
        }
    }
    let mut output = [0; 64];
    for (y, basis) in BASIS.iter().enumerate() {
        for x in 0..8 {
            let value: i64 = horizontal
                .iter()
                .zip(basis)
                .map(|(row, b)| row[x] * b)
                .sum();
            output[y * 8 + x] = clamp(((value + (1 << 27)) >> 28) as i32 + 128);
        }
    }
    output
}

fn block(
    bits: &mut Bits<'_, '_>,
    component: &mut Component,
    quant: &[u16; 64],
    dc: &Huffman,
    ac: &Huffman,
    x: usize,
    y: usize,
) -> Result<(), Error> {
    let size = dc.symbol(bits)?;
    if size > 11 {
        return Err(Error::Invalid("JPEG DC category"));
    }
    component.predictor += bits.signed(size)?;
    if !(-1024..=1023).contains(&component.predictor) {
        return Err(Error::Invalid("JPEG DC coefficient"));
    }
    let mut coefficients = [0i64; 64];
    coefficients[0] = i64::from(component.predictor) * i64::from(quant[0]);
    let mut index = 1;
    while index < 64 {
        let code = ac.symbol(bits)?;
        if code == 0 {
            break;
        }
        let run = usize::from(code >> 4);
        let size = code & 15;
        if size == 0 {
            if run != 15 || index + 16 > 64 {
                return Err(Error::Invalid("JPEG zero run"));
            }
            index += 16;
            continue;
        }
        index += run;
        if index >= 64 || size > 10 {
            return Err(Error::Invalid("JPEG AC coefficient"));
        }
        coefficients[ZIGZAG[index]] = i64::from(bits.signed(size)?) * i64::from(quant[index]);
        index += 1;
    }
    let samples = idct(&coefficients);
    for row in 0..8 {
        let offset = (y * 8 + row) * component.stride + x * 8;
        component.samples[offset..offset + 8].copy_from_slice(&samples[row * 8..row * 8 + 8]);
    }
    Ok(())
}

type Tables = [Option<Huffman>; 4];
type Quantization = [Option<[u16; 64]>; 4];

struct Decoder {
    quant: Quantization,
    dc: Tables,
    ac: Tables,
    frame: Option<Frame>,
    restart: usize,
}

impl Decoder {
    fn quantization(&mut self, mut segment: Cursor<'_>) -> Result<(), Error> {
        while !segment.done() {
            let selector = segment.byte()?;
            let precision = selector >> 4;
            let index = usize::from(selector & 15);
            if precision > 1 || index > 3 {
                return Err(Error::Invalid("JPEG quantization selector"));
            }
            let mut table = [0; 64];
            for value in &mut table {
                *value = if precision == 0 {
                    u16::from(segment.byte()?)
                } else {
                    segment.word()?
                };
                if *value == 0 {
                    return Err(Error::Invalid("JPEG zero quantizer"));
                }
            }
            self.quant[index] = Some(table);
        }
        Ok(())
    }

    fn huffman(&mut self, mut segment: Cursor<'_>) -> Result<(), Error> {
        while !segment.done() {
            let selector = segment.byte()?;
            let index = usize::from(selector & 15);
            if selector >> 4 > 1 || index > 3 {
                return Err(Error::Invalid("JPEG Huffman selector"));
            }
            let table = Huffman::read(&mut segment)?;
            if selector >> 4 == 0 {
                self.dc[index] = Some(table);
            } else {
                self.ac[index] = Some(table);
            }
        }
        Ok(())
    }

    fn scan(&mut self, mut segment: Cursor<'_>, cursor: &mut Cursor<'_>) -> Result<(), Error> {
        let frame = self
            .frame
            .as_mut()
            .ok_or(Error::Invalid("JPEG scan before frame"))?;
        let count = usize::from(segment.byte()?);
        if count == 0 || count > frame.components.len() {
            return Err(Error::Invalid("JPEG scan component count"));
        }
        let mut selectors = Vec::new();
        for _ in 0..count {
            let id = segment.byte()?;
            let tables = segment.byte()?;
            let index = frame
                .components
                .iter()
                .position(|component| component.id == id)
                .ok_or(Error::Invalid("JPEG scan component id"))?;
            let component = &frame.components[index];
            if component.complete || selectors.iter().any(|&(old, _, _)| old == index) {
                return Err(Error::Invalid("JPEG repeated scan component"));
            }
            let dc = self
                .dc
                .get(usize::from(tables >> 4))
                .and_then(Option::as_ref)
                .ok_or(Error::Invalid("JPEG missing DC table"))?;
            let ac = self
                .ac
                .get(usize::from(tables & 15))
                .and_then(Option::as_ref)
                .ok_or(Error::Invalid("JPEG missing AC table"))?;
            if self.quant[component.quant].is_none() {
                return Err(Error::Invalid("JPEG missing quantization table"));
            }
            selectors.push((index, dc, ac));
        }
        if segment.take(3)? != [0, 63, 0] || !segment.done() {
            return Err(Error::Unsupported("JPEG scan parameters"));
        }
        let (columns, rows) = if count == 1 {
            let component = &frame.components[selectors[0].0];
            (
                (frame.width as usize * component.h).div_ceil(8 * frame.h),
                (frame.height as usize * component.v).div_ceil(8 * frame.v),
            )
        } else {
            (
                (frame.width as usize).div_ceil(8 * frame.h),
                (frame.height as usize).div_ceil(8 * frame.v),
            )
        };
        let mut bits = Bits {
            cursor,
            value: 0,
            remaining: 0,
        };
        let mut restart = 0;
        for mcu in 0..columns * rows {
            if self.restart != 0 && mcu != 0 && mcu.is_multiple_of(self.restart) {
                bits.align()?;
                if bits.cursor.marker()? != 0xd0 + restart {
                    return Err(Error::Invalid("JPEG restart sequence"));
                }
                restart = (restart + 1) % 8;
                for &(index, _, _) in &selectors {
                    frame.components[index].predictor = 0;
                }
            }
            for &(index, dc, ac) in &selectors {
                let component = &mut frame.components[index];
                let (h, v) = if count == 1 {
                    (1, 1)
                } else {
                    (component.h, component.v)
                };
                for y in 0..v {
                    for x in 0..h {
                        block(
                            &mut bits,
                            component,
                            self.quant[component.quant]
                                .as_ref()
                                .ok_or(Error::Invalid("JPEG missing quantization table"))?,
                            dc,
                            ac,
                            (mcu % columns) * h + x,
                            (mcu / columns) * v + y,
                        )?;
                    }
                }
            }
        }
        bits.align()?;
        for &(index, _, _) in &selectors {
            frame.components[index].complete = true;
        }
        Ok(())
    }
}

pub(crate) fn decode(input: &[u8]) -> Result<Image, Error> {
    let mut cursor = Cursor {
        data: input,
        position: 0,
    };
    if cursor.word()? != 0xffd8 {
        return Err(Error::Invalid("JPEG signature"));
    }
    let mut decoder = Decoder {
        quant: [None; 4],
        dc: std::array::from_fn(|_| None),
        ac: std::array::from_fn(|_| None),
        frame: None,
        restart: 0,
    };
    loop {
        match cursor.marker()? {
            0xd9 => {
                return decoder
                    .frame
                    .ok_or(Error::Invalid("JPEG missing frame"))?
                    .image();
            }
            0xc0 => {
                if decoder.frame.is_some() {
                    return Err(Error::Invalid("JPEG multiple frames"));
                }
                decoder.frame = Some(Frame::read(cursor.segment()?)?);
            }
            0xc1..=0xc3 | 0xc5..=0xcf => {
                return Err(Error::Unsupported("progressive/arithmetic JPEG"));
            }
            0xdb => decoder.quantization(cursor.segment()?)?,
            0xc4 => decoder.huffman(cursor.segment()?)?,
            0xdd => {
                let mut segment = cursor.segment()?;
                decoder.restart = usize::from(segment.word()?);
                if !segment.done() {
                    return Err(Error::Invalid("JPEG restart length"));
                }
            }
            0xda => {
                let header = cursor.segment()?;
                decoder.scan(header, &mut cursor)?;
            }
            0xee => {
                let segment = cursor.segment()?;
                if segment.data.starts_with(b"Adobe") {
                    let transform = *segment.data.get(11).ok_or(Error::Truncated)?;
                    if transform != 1 {
                        return Err(Error::Unsupported("JPEG Adobe color transform"));
                    }
                }
            }
            0xe0..=0xef | 0xfe => {
                cursor.segment()?;
            }
            _ => return Err(Error::Unsupported("JPEG marker")),
        }
    }
}

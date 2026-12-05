// SPDX-License-Identifier: GPL-3.0-or-later

//! Text measurement and layout over the clean-room font parser: advances
//! with format-0 kerning, word wrapping, horizontal and vertical alignment,
//! metrics and hit testing. Semantics follow the public DirectWrite
//! documentation of `IDWriteTextLayout` within the documented scope: a
//! single uniform format, ASCII space word breaks, left-to-right text.

use crate::ttf::Font;

const MAX_TEXT_CHARS: usize = 16384;
const MAX_LINES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlignment {
    Leading,
    Trailing,
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParagraphAlignment {
    Near,
    Center,
    Far,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutMetrics {
    /// Width of the longest laid-out line in device units.
    pub width: f64,
    /// Total height of the laid-out lines in device units.
    pub height: f64,
    pub line_count: u32,
    /// Left/top of the layout box after vertical alignment.
    pub left: f64,
    pub top: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitTestResult {
    /// Insertion index in the character sequence.
    pub text_position: u32,
    /// True when the hit lands on the trailing edge of the glyph.
    pub is_trailing: bool,
    /// True when the point is inside the laid-out text bounds.
    pub inside: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PlacedGlyph {
    pub glyph: u16,
    /// Pen x of the glyph origin (left side bearing reference).
    pub x: f64,
    /// Baseline y in device units relative to the layout box origin.
    pub baseline: f64,
    /// Character index this glyph was produced from.
    pub cluster: u32,
    pub advance: f64,
}

/// One uniform-format text layout over a single font face.
pub struct TextLayout<'a> {
    pub font: &'a Font,
    pub text: Vec<char>,
    /// Em size in device units (pixels per em).
    pub font_size: f64,
    pub max_width: f64,
    pub max_height: f64,
    pub word_wrapping: bool,
    pub h_align: TextAlignment,
    pub v_align: ParagraphAlignment,
}

impl<'a> TextLayout<'a> {
    pub fn new(font: &'a Font, text: &str, font_size: f64) -> Self {
        Self {
            font,
            text: text.chars().take(MAX_TEXT_CHARS).collect(),
            font_size,
            max_width: f64::INFINITY,
            max_height: f64::INFINITY,
            word_wrapping: true,
            h_align: TextAlignment::Leading,
            v_align: ParagraphAlignment::Near,
        }
    }

    pub fn scale(&self) -> f64 {
        self.font_size / f64::from(self.font.metrics().units_per_em)
    }

    /// Line height in device units: (ascent - descent + lineGap) scaled.
    pub fn line_height(&self) -> f64 {
        let m = self.font.metrics();
        (f64::from(m.ascent) - f64::from(m.descent) + f64::from(m.line_gap)) * self.scale()
    }

    fn ascent_px(&self) -> f64 {
        f64::from(self.font.metrics().ascent) * self.scale()
    }

    /// Shaped glyph sequence in logical order: positions are relative to
    /// the start of their line, before alignment and wrapping. Returns
    /// (glyph, advance, cluster) rows.
    fn shape(&self) -> Vec<(u16, f64, u32)> {
        let scale = self.scale();
        let mut out = Vec::with_capacity(self.text.len());
        let mut prev = 0u16;
        for (index, &ch) in self.text.iter().enumerate() {
            let glyph = self.font.glyph_index(ch as u32);
            let kern = if prev != 0 && glyph != 0 {
                f64::from(self.font.kern_pair(prev, glyph)) * scale
            } else {
                0.0
            };
            let advance = f64::from(self.font.glyph_metrics(glyph).advance_width) * scale + kern;
            out.push((glyph, advance, index as u32));
            prev = glyph;
        }
        out
    }

    /// Lay out lines. Returns per-line glyph rows with device x positions
    /// relative to the line origin, the line widths, and baselines.
    fn layout_lines(&self) -> (Vec<Vec<PlacedGlyph>>, Vec<f64>, Vec<f64>) {
        let shaped = self.shape();
        let line_height = self.line_height();
        // Split into words on ASCII spaces; newlines force a break.
        // A word keeps its trailing spaces for measurement but trailing
        // whitespace at a wrap point is not advanced, matching the public
        // trimming behavior.
        let mut lines: Vec<Vec<PlacedGlyph>> = Vec::new();
        let mut widths: Vec<f64> = Vec::new();
        let mut baselines: Vec<f64> = Vec::new();
        let mut current: Vec<PlacedGlyph> = Vec::new();
        let mut pen = 0.0f64;
        let finish_line = |lines: &mut Vec<Vec<PlacedGlyph>>,
                           widths: &mut Vec<f64>,
                           baselines: &mut Vec<f64>,
                           current: &mut Vec<PlacedGlyph>,
                           pen: f64| {
            if lines.len() >= MAX_LINES {
                return false;
            };
            widths.push(pen);
            baselines.push(0.0); // baselines assigned after line count
            lines.push(std::mem::take(current));
            true
        };
        // Word-by-word accumulation. We iterate clusters grouped into
        // maximal non-space runs plus their trailing spaces.
        let mut i = 0usize;
        let mut force_break = false;
        while i < shaped.len() {
            // Measure the next word (non-space run) plus trailing spaces.
            let mut end = i;
            let mut word_width = 0.0f64;
            let mut width_no_trailing = 0.0f64;
            let mut saw_space = false;
            let mut newline_at: Option<usize> = None;
            while end < shaped.len() {
                let ch = self.text[shaped[end].2 as usize];
                if ch == '\n' {
                    newline_at = Some(end);
                    break;
                }
                let is_space = ch == ' ';
                if is_space {
                    saw_space = true;
                    word_width += shaped[end].1;
                } else {
                    if saw_space {
                        break;
                    }
                    word_width += shaped[end].1;
                    width_no_trailing = word_width;
                }
                end += 1;
            }
            let wrap = self.word_wrapping
                && self.max_width.is_finite()
                && pen > 0.0
                && pen + width_no_trailing > self.max_width
                && width_no_trailing > 0.0;
            if wrap || force_break {
                if !finish_line(&mut lines, &mut widths, &mut baselines, &mut current, pen) {
                    return (lines, widths, baselines);
                }
                pen = 0.0;
                force_break = false;
                // Skip leading spaces at the start of the wrapped line.
                while i < shaped.len() && self.text[shaped[i].2 as usize] == ' ' {
                    i += 1;
                }
                continue;
            }
            // Place the word.
            for row in &shaped[i..end] {
                current.push(PlacedGlyph {
                    glyph: row.0,
                    x: pen,
                    baseline: 0.0,
                    cluster: row.2,
                    advance: row.1,
                });
                pen += row.1;
            }
            i = end;
            if let Some(nl) = newline_at {
                // Consume through the newline and force a break.
                if nl < shaped.len() {
                    i = nl + 1;
                }
                force_break = true;
            }
        }
        finish_line(&mut lines, &mut widths, &mut baselines, &mut current, pen);
        // Assign baselines: first baseline sits at ascent below the top of
        // the first line box.
        let ascent = self.ascent_px();
        for (row, baseline) in baselines.iter_mut().enumerate() {
            *baseline = ascent + line_height * row as f64;
        }
        for (line, baseline) in lines.iter_mut().zip(baselines.iter().copied()) {
            for glyph in line.iter_mut() {
                glyph.baseline = baseline;
            }
        }
        (lines, widths, baselines)
    }

    /// Compute the layout metrics for the current configuration.
    pub fn metrics(&self) -> LayoutMetrics {
        let (_, widths, baselines) = self.layout_lines();
        let width = widths.iter().copied().fold(0.0, f64::max);
        let height = if baselines.is_empty() {
            0.0
        } else {
            self.line_height() * baselines.len() as f64
        };
        let top = match self.v_align {
            ParagraphAlignment::Near => 0.0,
            ParagraphAlignment::Center => ((self.max_height - height) / 2.0)
                .max(0.0)
                .min(self.max_height),
            ParagraphAlignment::Far => (self.max_height - height).max(0.0).min(self.max_height),
        };
        LayoutMetrics {
            width,
            height,
            line_count: baselines.len() as u32,
            left: 0.0,
            top: if self.max_height.is_finite() {
                top
            } else {
                0.0
            },
        }
    }

    /// Glyphs placed in device units inside the layout box, aligned.
    pub fn placed_glyphs(&self) -> Vec<PlacedGlyph> {
        let (mut lines, widths, _) = self.layout_lines();
        let metrics = self.metrics();
        let mut out = Vec::new();
        for (line, width) in lines.iter_mut().zip(widths.iter().copied()) {
            let x_offset = match self.h_align {
                TextAlignment::Leading => 0.0,
                TextAlignment::Center => {
                    if self.max_width.is_finite() {
                        ((self.max_width - width) / 2.0).max(0.0)
                    } else {
                        0.0
                    }
                }
                TextAlignment::Trailing => {
                    if self.max_width.is_finite() {
                        (self.max_width - width).max(0.0)
                    } else {
                        0.0
                    }
                }
            };
            for glyph in line.iter() {
                out.push(PlacedGlyph {
                    x: glyph.x + x_offset,
                    baseline: glyph.baseline + metrics.top,
                    ..*glyph
                });
            }
        }
        out
    }

    /// DWRITE_HIT_TEST_METRICS for a point in the layout box coordinate
    /// space: nearest insertion position, trailing-edge flag and whether
    /// the point fell inside any laid-out line box.
    pub fn hit_test_point(&self, x: f64, y: f64) -> HitTestResult {
        let glyphs = self.placed_glyphs();
        let line_height = self.line_height();
        let metrics = self.metrics();
        let mut inside = false;
        // Find the line containing y, or the nearest line.
        let mut best: Option<(u32, bool, f64)> = None; // (position, trailing, distance)
        let mut lines: Vec<Vec<&PlacedGlyph>> = Vec::new();
        for glyph in &glyphs {
            let row = ((glyph.baseline - metrics.top - self.ascent_px()) / line_height)
                .round()
                .max(0.0) as usize;
            while lines.len() <= row {
                lines.push(Vec::new());
            }
            lines[row].push(glyph);
        }
        for line in &lines {
            let Some(first) = line.first() else {
                continue;
            };
            let line_top = first.baseline - self.ascent_px();
            let line_bottom = line_top + line_height;
            if y >= line_top && y < line_bottom {
                inside = true;
            }
            let vertical_distance = if y < line_top {
                line_top - y
            } else if y >= line_bottom {
                y - line_bottom
            } else {
                0.0
            };
            for glyph in line.iter() {
                let mid = glyph.x + glyph.advance / 2.0;
                let (position, trailing, distance) = if x < mid {
                    (
                        glyph.cluster,
                        false,
                        vertical_distance + (x - glyph.x).abs(),
                    )
                } else {
                    (
                        glyph.cluster,
                        true,
                        vertical_distance + (x - (glyph.x + glyph.advance)).abs(),
                    )
                };
                let replace = match best {
                    None => true,
                    Some((_, _, d)) => distance < d,
                };
                if replace {
                    best = Some((position, trailing, distance));
                }
            }
        }
        match best {
            Some((position, trailing, _)) => HitTestResult {
                text_position: position,
                is_trailing: trailing,
                inside,
            },
            None => HitTestResult {
                text_position: 0,
                is_trailing: false,
                inside: false,
            },
        }
    }

    /// Caret coordinates of an insertion position: the x of the glyph at
    /// `position` (trailing edge when `trailing` is set) and the top of its
    /// line box, in layout box coordinates.
    pub fn hit_test_text_position(&self, position: u32, trailing: bool) -> (f64, f64) {
        let glyphs = self.placed_glyphs();
        for glyph in &glyphs {
            if glyph.cluster == position {
                let x = if trailing {
                    glyph.x + glyph.advance
                } else {
                    glyph.x
                };
                return (x, glyph.baseline - self.ascent_px());
            }
        }
        // Beyond the end: after the last glyph.
        if let Some(last) = glyphs.last() {
            return (last.x + last.advance, last.baseline - self.ascent_px());
        }
        (0.0, 0.0)
    }
}

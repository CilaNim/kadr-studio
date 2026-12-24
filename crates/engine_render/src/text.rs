//! Text layout engine, pure-Rust `.ttf`/`.otf` byte loader with embedded ASCII + Cyrillic
//! fallback bitmap glyphs, styling (solid/gradient fill, stroke, shadow, background pill),
//! and In/Out/Loop animation evaluation.

use std::collections::HashMap;
use std::f32::consts::PI;

use crate::error::RenderError;
use crate::params::{RgbaImageF32, TextAnimation, TextFill, TextOverlayParams};

/// Evaluated animation state for a text overlay at a specific `local_time_sec`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextAnimState {
    pub opacity_mult: f32,
    pub offset_x_px: f32,
    pub offset_y_px: f32,
    pub scale: f32,
    pub visible_chars: usize,
}

/// Evaluate combined In / Out / Loop animations for a text overlay.
pub fn evaluate_text_animation(params: &TextOverlayParams) -> TextAnimState {
    let total_chars = params.text.chars().count();
    let t = params.local_time_sec.max(0.0);
    let dur = params.clip_duration_sec.max(0.01);
    let in_dur = params.anim_in_duration_sec.max(0.01).min(dur * 0.5);
    let out_dur = params.anim_out_duration_sec.max(0.01).min(dur * 0.5);

    let mut state = TextAnimState {
        opacity_mult: 1.0,
        offset_x_px: 0.0,
        offset_y_px: 0.0,
        scale: 1.0,
        visible_chars: total_chars,
    };

    let slide_dist = params.font_size_px * 1.4;

    // In animation
    if params.anim_in != TextAnimation::None && t < in_dur {
        let p = (t / in_dur).clamp(0.0, 1.0);
        let ease = ease_out_cubic(p);
        match params.anim_in {
            TextAnimation::Fade => state.opacity_mult *= ease,
            TextAnimation::SlideUp => {
                state.opacity_mult *= ease;
                state.offset_y_px += (1.0 - ease) * slide_dist;
            }
            TextAnimation::SlideDown => {
                state.opacity_mult *= ease;
                state.offset_y_px -= (1.0 - ease) * slide_dist;
            }
            TextAnimation::SlideLeft => {
                state.opacity_mult *= ease;
                state.offset_x_px += (1.0 - ease) * slide_dist;
            }
            TextAnimation::SlideRight => {
                state.opacity_mult *= ease;
                state.offset_x_px -= (1.0 - ease) * slide_dist;
            }
            TextAnimation::Pop => {
                state.opacity_mult *= (p * 3.0).clamp(0.0, 1.0);
                state.scale *= ease_out_back(p);
            }
            TextAnimation::Typewriter => {
                state.visible_chars = ((total_chars as f32) * p).ceil() as usize;
            }
            TextAnimation::Bounce => {
                state.offset_y_px -= bounce_offset(p) * slide_dist * 0.8;
            }
            TextAnimation::Pulse => {
                state.scale *= 1.0 + (p * PI).sin() * 0.12;
            }
            TextAnimation::None => {}
        }
    }

    // Out animation
    let out_start = (dur - out_dur).max(0.0);
    if params.anim_out != TextAnimation::None && t > out_start {
        let p = ((t - out_start) / out_dur).clamp(0.0, 1.0);
        let inv = 1.0 - ease_in_cubic(p);
        match params.anim_out {
            TextAnimation::Fade => state.opacity_mult *= inv,
            TextAnimation::SlideUp => {
                state.opacity_mult *= inv;
                state.offset_y_px -= (1.0 - inv) * slide_dist;
            }
            TextAnimation::SlideDown => {
                state.opacity_mult *= inv;
                state.offset_y_px += (1.0 - inv) * slide_dist;
            }
            TextAnimation::SlideLeft => {
                state.opacity_mult *= inv;
                state.offset_x_px -= (1.0 - inv) * slide_dist;
            }
            TextAnimation::SlideRight => {
                state.opacity_mult *= inv;
                state.offset_x_px += (1.0 - inv) * slide_dist;
            }
            TextAnimation::Pop => {
                state.opacity_mult *= inv;
                state.scale *= inv.max(0.05);
            }
            TextAnimation::Typewriter => {
                state.visible_chars = state
                    .visible_chars
                    .min(((total_chars as f32) * (1.0 - p)).ceil() as usize);
            }
            TextAnimation::Bounce => {
                state.opacity_mult *= inv;
                state.offset_y_px += (1.0 - inv) * slide_dist * 0.5;
            }
            TextAnimation::Pulse => {
                state.opacity_mult *= inv;
                state.scale *= 1.0 + (p * PI).sin() * 0.1;
            }
            TextAnimation::None => {}
        }
    }

    // Loop animation
    match params.anim_loop {
        TextAnimation::Pulse => {
            state.scale *= 1.0 + (t * 2.0 * PI * 1.4).sin() * 0.06;
        }
        TextAnimation::Bounce => {
            let phase = (t * 1.6).fract();
            state.offset_y_px -= (phase * PI).sin() * params.font_size_px * 0.22;
        }
        TextAnimation::Fade => {
            state.opacity_mult *= 0.65 + 0.35 * (t * 2.0 * PI).cos();
        }
        _ => {}
    }

    state.opacity_mult = state.opacity_mult.clamp(0.0, 1.0);
    state
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[inline]
fn ease_in_cubic(t: f32) -> f32 {
    t * t * t
}

#[inline]
fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

#[inline]
fn bounce_offset(t: f32) -> f32 {
    if t >= 1.0 {
        return 0.0;
    }
    let decay = (1.0 - t).powi(2);
    (t * PI * 3.0).sin().abs() * decay
}

/// Loaded font face supporting TrueType (`glyf`) outlines and embedded bitmap fallback glyphs.
#[derive(Debug, Clone)]
pub struct FontFace {
    name: String,
    is_fallback: bool,
    raw_sfnt: Option<TrueTypeData>,
}

#[derive(Debug, Clone)]
struct TrueTypeData {
    bytes: Vec<u8>,
    units_per_em: f32,
    ascender: f32,
    num_glyphs: u16,
    num_h_metrics: u16,
    index_to_loc_format: i16,
    loca_offset: usize,
    glyf_offset: usize,
    hmtx_offset: usize,
    cmap: HashMap<u32, u16>,
}

#[derive(Debug, Clone, Copy)]
struct OutlinePoint {
    x: f32,
    y: f32,
    on_curve: bool,
}

impl FontFace {
    /// Built-in crisp bitmap fallback font supporting ASCII and Cyrillic.
    pub fn fallback() -> Self {
        Self {
            name: String::from("KadrFallback5x7"),
            is_fallback: true,
            raw_sfnt: None,
        }
    }

    /// Font display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// True if using the built-in bitmap glyph renderer instead of SFNT vector outlines.
    pub fn is_fallback(&self) -> bool {
        self.is_fallback
    }

    /// Load a `.ttf` or `.otf` font from raw bytes.
    ///
    /// TrueType (`glyf`) outlines are parsed and rasterized directly. CFF-based `.otf` fonts
    /// (`OTTO` magic) are validated and gracefully mapped to the embedded glyph rasterizer so
    /// text rendering never fails unexpectedly.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RenderError> {
        if bytes.len() < 12 {
            return Err(RenderError::InvalidFont(
                "font payload too short (< 12 bytes)".to_string(),
            ));
        }
        let sfnt_version = read_u32_be(bytes, 0)?;
        let is_ttf = sfnt_version == 0x0001_0000 || sfnt_version == 0x7472_7565; // `true`
        let is_otf = sfnt_version == 0x4f54_544f; // `OTTO`
        if !is_ttf && !is_otf {
            return Err(RenderError::InvalidFont(format!(
                "unsupported SFNT signature 0x{sfnt_version:08x}; expected TTF or OTF"
            )));
        }

        let num_tables = read_u16_be(bytes, 4)? as usize;
        if bytes.len() < 12 + num_tables * 16 {
            return Err(RenderError::InvalidFont(
                "truncated SFNT table directory".to_string(),
            ));
        }

        let mut tables: HashMap<[u8; 4], (usize, usize)> = HashMap::new();
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let mut tag = [0u8; 4];
            tag.copy_from_slice(&bytes[rec..rec + 4]);
            let offset = read_u32_be(bytes, rec + 8)? as usize;
            let length = read_u32_be(bytes, rec + 12)? as usize;
            if offset.saturating_add(length) > bytes.len() {
                return Err(RenderError::InvalidFont(format!(
                    "table `{}` extends past end of file",
                    String::from_utf8_lossy(&tag)
                )));
            }
            tables.insert(tag, (offset, length));
        }

        // If OTF/CFF without `glyf`, return validated fallback face.
        if !tables.contains_key(b"glyf")
            || !tables.contains_key(b"loca")
            || !tables.contains_key(b"head")
            || !tables.contains_key(b"hhea")
            || !tables.contains_key(b"maxp")
            || !tables.contains_key(b"hmtx")
            || !tables.contains_key(b"cmap")
        {
            let name = if is_otf {
                String::from("OpenType-CFF (fallback raster)")
            } else {
                String::from("TrueType (incomplete tables)")
            };
            return Ok(Self {
                name,
                is_fallback: true,
                raw_sfnt: None,
            });
        }

        let (head_off, _) = tables[b"head"];
        let (hhea_off, _) = tables[b"hhea"];
        let (maxp_off, _) = tables[b"maxp"];
        let (hmtx_off, _) = tables[b"hmtx"];
        let (loca_off, _) = tables[b"loca"];
        let (glyf_off, _) = tables[b"glyf"];
        let (cmap_off, cmap_len) = tables[b"cmap"];

        let units_per_em = read_u16_be(bytes, head_off + 18)? as f32;
        if units_per_em < 1.0 {
            return Err(RenderError::InvalidFont("unitsPerEm is zero".to_string()));
        }
        let index_to_loc_format = read_i16_be(bytes, head_off + 50)?;
        let ascender = read_i16_be(bytes, hhea_off + 4)? as f32;
        let num_h_metrics = read_u16_be(bytes, hhea_off + 34)?;
        let num_glyphs = read_u16_be(bytes, maxp_off + 4)?;

        let cmap = parse_cmap(&bytes[cmap_off..cmap_off + cmap_len])?;
        let name = tables
            .get(b"name")
            .and_then(|&(off, len)| parse_font_family_name(&bytes[off..off + len]))
            .unwrap_or_else(|| String::from("Custom TTF"));

        Ok(Self {
            name,
            is_fallback: false,
            raw_sfnt: Some(TrueTypeData {
                bytes: bytes.to_vec(),
                units_per_em,
                ascender,
                num_glyphs,
                num_h_metrics,
                index_to_loc_format,
                loca_offset: loca_off,
                glyf_offset: glyf_off,
                hmtx_offset: hmtx_off,
                cmap,
            }),
        })
    }

    fn rasterize_glyph(&self, ch: char, font_size_px: f32) -> RasterGlyph {
        if let Some(ref tt) = self.raw_sfnt {
            if let Some(&gid) = tt.cmap.get(&(ch as u32)) {
                if let Some(g) = tt.rasterize(gid, font_size_px) {
                    return g;
                }
            }
        }
        rasterize_fallback_glyph(ch, font_size_px)
    }
}

struct RasterGlyph {
    width: u32,
    height: u32,
    advance_px: f32,
    bearing_x: i32,
    bearing_y: i32,
    /// Coverage alpha `[0.0, 1.0]` row-major.
    alpha: Vec<f32>,
}

impl TrueTypeData {
    fn glyph_advance(&self, gid: u16, scale: f32) -> f32 {
        if self.num_h_metrics == 0 {
            return scale * self.units_per_em * 0.5;
        }
        let idx = (gid as usize).min(self.num_h_metrics as usize - 1);
        let off = self.hmtx_offset + idx * 4;
        read_u16_be(&self.bytes, off)
            .map(|aw| aw as f32 * scale)
            .unwrap_or(scale * self.units_per_em * 0.5)
    }

    fn glyph_range(&self, gid: u16) -> Option<(usize, usize)> {
        if gid >= self.num_glyphs {
            return None;
        }
        let (start, end) = if self.index_to_loc_format == 0 {
            let off_a = self.loca_offset.checked_add(gid as usize * 2)?;
            let off_b = self.loca_offset.checked_add((gid as usize + 1) * 2)?;
            let a = (read_u16_be(&self.bytes, off_a).ok()? as usize).checked_mul(2)?;
            let b = (read_u16_be(&self.bytes, off_b).ok()? as usize).checked_mul(2)?;
            (a, b)
        } else {
            let off_a = self.loca_offset.checked_add(gid as usize * 4)?;
            let off_b = self.loca_offset.checked_add((gid as usize + 1) * 4)?;
            let a = read_u32_be(&self.bytes, off_a).ok()? as usize;
            let b = read_u32_be(&self.bytes, off_b).ok()? as usize;
            (a, b)
        };
        let abs_start = self.glyf_offset.checked_add(start)?;
        let abs_end = self.glyf_offset.checked_add(end)?;
        if abs_end <= abs_start || abs_end > self.bytes.len() {
            return None;
        }
        Some((abs_start, abs_end))
    }

    fn load_contours(&self, gid: u16, depth: u8) -> Vec<Vec<OutlinePoint>> {
        if depth > 4 {
            return Vec::new();
        }
        let Some((start, end)) = self.glyph_range(gid) else {
            return Vec::new();
        };
        let slice = &self.bytes[start..end];
        if slice.len() < 10 {
            return Vec::new();
        }
        let Ok(num_contours) = read_i16_be(slice, 0) else {
            return Vec::new();
        };
        if num_contours == 0 {
            return Vec::new();
        }
        if num_contours > 0 {
            parse_simple_glyph(slice, num_contours as usize)
        } else {
            self.parse_compound_glyph(slice, depth + 1)
        }
    }

    fn parse_compound_glyph(&self, slice: &[u8], depth: u8) -> Vec<Vec<OutlinePoint>> {
        let mut out = Vec::new();
        let mut pos = 10usize;
        const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
        const WE_HAVE_A_SCALE: u16 = 0x0008;
        const MORE_COMPONENTS: u16 = 0x0020;
        const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
        const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;

        while let Ok(flags) = read_u16_be(slice, pos) {
            let Ok(sub_gid) = read_u16_be(slice, pos + 2) else {
                break;
            };
            pos += 4;
            let (tx, ty) = if (flags & ARG_1_AND_2_ARE_WORDS) != 0 {
                let x = read_i16_be(slice, pos).unwrap_or(0) as f32;
                let y = read_i16_be(slice, pos + 2).unwrap_or(0) as f32;
                pos += 4;
                (x, y)
            } else {
                if pos + 2 > slice.len() {
                    break;
                }
                let x = slice[pos] as i8 as f32;
                let y = slice[pos + 1] as i8 as f32;
                pos += 2;
                (x, y)
            };

            let (mut a, mut b, mut c, mut d) = (1.0f32, 0.0f32, 0.0f32, 1.0f32);
            if (flags & WE_HAVE_A_SCALE) != 0 {
                let s = read_i16_be(slice, pos).unwrap_or(16384) as f32 / 16384.0;
                pos += 2;
                a = s;
                d = s;
            } else if (flags & WE_HAVE_AN_X_AND_Y_SCALE) != 0 {
                a = read_i16_be(slice, pos).unwrap_or(16384) as f32 / 16384.0;
                d = read_i16_be(slice, pos + 2).unwrap_or(16384) as f32 / 16384.0;
                pos += 4;
            } else if (flags & WE_HAVE_A_TWO_BY_TWO) != 0 {
                a = read_i16_be(slice, pos).unwrap_or(16384) as f32 / 16384.0;
                b = read_i16_be(slice, pos + 2).unwrap_or(0) as f32 / 16384.0;
                c = read_i16_be(slice, pos + 4).unwrap_or(0) as f32 / 16384.0;
                d = read_i16_be(slice, pos + 6).unwrap_or(16384) as f32 / 16384.0;
                pos += 8;
            }

            for contour in self.load_contours(sub_gid, depth) {
                let transformed = contour
                    .into_iter()
                    .map(|pt| OutlinePoint {
                        x: a * pt.x + c * pt.y + tx,
                        y: b * pt.x + d * pt.y + ty,
                        on_curve: pt.on_curve,
                    })
                    .collect();
                out.push(transformed);
            }

            if (flags & MORE_COMPONENTS) == 0 {
                break;
            }
        }
        out
    }

    fn rasterize(&self, gid: u16, font_size_px: f32) -> Option<RasterGlyph> {
        let scale = font_size_px / self.units_per_em;
        let advance_px = self.glyph_advance(gid, scale);
        let contours = self.load_contours(gid, 0);
        if contours.is_empty() {
            return Some(RasterGlyph {
                width: 0,
                height: 0,
                advance_px,
                bearing_x: 0,
                bearing_y: 0,
                alpha: Vec::new(),
            });
        }

        // Flatten quadratic Bezier contours into line segments.
        let mut edges: Vec<((f32, f32), (f32, f32))> = Vec::new();
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;

        let baseline_y = self.ascender * scale;
        for contour in contours {
            let poly = flatten_contour(&contour, scale, baseline_y);
            if poly.len() < 3 {
                continue;
            }
            for i in 0..poly.len() {
                let p0 = poly[i];
                let p1 = poly[(i + 1) % poly.len()];
                min_x = min_x.min(p0.0);
                max_x = max_x.max(p0.0);
                min_y = min_y.min(p0.1);
                max_y = max_y.max(p0.1);
                edges.push((p0, p1));
            }
        }

        if edges.is_empty() || min_x >= max_x || min_y >= max_y {
            return Some(RasterGlyph {
                width: 0,
                height: 0,
                advance_px,
                bearing_x: 0,
                bearing_y: 0,
                alpha: Vec::new(),
            });
        }

        let x0 = min_x.floor() as i32;
        let y0 = min_y.floor() as i32;
        let width = ((max_x.ceil() as i32 - x0).max(1)) as u32;
        let height = ((max_y.ceil() as i32 - y0).max(1)) as u32;
        // Guard against pathological glyphs.
        if width > 512 || height > 512 {
            return None;
        }

        // 2x2 supersampled scanline even-odd rasterizer.
        let mut alpha = vec![0.0f32; (width * height) as usize];
        let mut xs = Vec::with_capacity(16);
        for py in 0..height {
            for sy in 0..2 {
                let scan_y = y0 as f32 + py as f32 + (sy as f32 + 0.5) * 0.5;
                xs.clear();
                for &(a, b) in &edges {
                    if (a.1 <= scan_y && b.1 > scan_y) || (b.1 <= scan_y && a.1 > scan_y) {
                        let t = (scan_y - a.1) / (b.1 - a.1);
                        xs.push(a.0 + t * (b.0 - a.0));
                    }
                }
                xs.sort_by(|a, b| a.total_cmp(b));
                for pair in xs.as_chunks::<2>().0.iter() {
                    let start = (pair[0] - x0 as f32).max(0.0);
                    let end = (pair[1] - x0 as f32).min(width as f32);
                    if end <= start {
                        continue;
                    }
                    let ix0 = start.floor() as u32;
                    let ix1 = end.ceil() as u32;
                    for px in ix0..ix1.min(width) {
                        let cov = (end.min(px as f32 + 1.0) - start.max(px as f32)).max(0.0);
                        alpha[(py * width + px) as usize] += cov * 0.5;
                    }
                }
            }
        }

        Some(RasterGlyph {
            width,
            height,
            advance_px,
            bearing_x: x0,
            bearing_y: y0,
            alpha,
        })
    }
}

fn flatten_contour(contour: &[OutlinePoint], scale: f32, baseline_y: f32) -> Vec<(f32, f32)> {
    if contour.is_empty() {
        return Vec::new();
    }
    let to_px = |p: OutlinePoint| (p.x * scale, baseline_y - p.y * scale);

    // Ensure starting point is on-curve.
    let mut expanded: Vec<OutlinePoint> = Vec::with_capacity(contour.len() + 2);
    let n = contour.len();
    for i in 0..n {
        let cur = contour[i];
        let next = contour[(i + 1) % n];
        expanded.push(cur);
        if !cur.on_curve && !next.on_curve {
            expanded.push(OutlinePoint {
                x: 0.5 * (cur.x + next.x),
                y: 0.5 * (cur.y + next.y),
                on_curve: true,
            });
        }
    }

    let start_idx = expanded.iter().position(|p| p.on_curve).unwrap_or(0);
    let mut poly = Vec::with_capacity(expanded.len() * 2);
    let m = expanded.len();
    let mut i = 0usize;
    let first = to_px(expanded[start_idx]);
    poly.push(first);
    let mut last = first;

    while i < m {
        let next = expanded[(start_idx + i + 1) % m];
        if next.on_curve {
            let p = to_px(next);
            poly.push(p);
            last = p;
            i += 1;
        } else {
            let ctrl = to_px(next);
            let end_pt = expanded[(start_idx + i + 2) % m];
            let end = to_px(end_pt);
            const STEPS: usize = 6;
            for s in 1..=STEPS {
                let t = s as f32 / STEPS as f32;
                let mt = 1.0 - t;
                let qx = mt * mt * last.0 + 2.0 * mt * t * ctrl.0 + t * t * end.0;
                let qy = mt * mt * last.1 + 2.0 * mt * t * ctrl.1 + t * t * end.1;
                poly.push((qx, qy));
            }
            last = end;
            i += 2;
        }
    }
    poly
}

fn parse_simple_glyph(slice: &[u8], num_contours: usize) -> Vec<Vec<OutlinePoint>> {
    if slice.len() < 12 + num_contours * 2 {
        return Vec::new();
    }
    let mut end_pts = Vec::with_capacity(num_contours);
    for i in 0..num_contours {
        let Ok(ep) = read_u16_be(slice, 10 + i * 2) else {
            return Vec::new();
        };
        end_pts.push(ep as usize);
    }
    let total_pts = end_pts.last().copied().unwrap_or(0) + 1;
    let mut pos = 10 + num_contours * 2;
    let Ok(inst_len) = read_u16_be(slice, pos) else {
        return Vec::new();
    };
    pos += 2 + inst_len as usize;

    // Decode flags (with repeat flag 0x08).
    let mut flags = Vec::with_capacity(total_pts);
    while flags.len() < total_pts && pos < slice.len() {
        let f = slice[pos];
        pos += 1;
        flags.push(f);
        if (f & 0x08) != 0 && pos < slice.len() {
            let repeat = slice[pos] as usize;
            pos += 1;
            for _ in 0..repeat {
                if flags.len() >= total_pts {
                    break;
                }
                flags.push(f);
            }
        }
    }
    if flags.len() != total_pts {
        return Vec::new();
    }

    let mut xs = vec![0i32; total_pts];
    let mut cur_x = 0i32;
    for (i, &f) in flags.iter().enumerate() {
        if (f & 0x02) != 0 {
            if pos >= slice.len() {
                return Vec::new();
            }
            let dx = slice[pos] as i32;
            pos += 1;
            cur_x += if (f & 0x10) != 0 { dx } else { -dx };
        } else if (f & 0x10) == 0 {
            let Ok(dx) = read_i16_be(slice, pos) else {
                return Vec::new();
            };
            pos += 2;
            cur_x += dx as i32;
        }
        xs[i] = cur_x;
    }

    let mut ys = vec![0i32; total_pts];
    let mut cur_y = 0i32;
    for (i, &f) in flags.iter().enumerate() {
        if (f & 0x04) != 0 {
            if pos >= slice.len() {
                return Vec::new();
            }
            let dy = slice[pos] as i32;
            pos += 1;
            cur_y += if (f & 0x20) != 0 { dy } else { -dy };
        } else if (f & 0x20) == 0 {
            let Ok(dy) = read_i16_be(slice, pos) else {
                return Vec::new();
            };
            pos += 2;
            cur_y += dy as i32;
        }
        ys[i] = cur_y;
    }

    let mut contours = Vec::with_capacity(num_contours);
    let mut start = 0usize;
    for end in end_pts {
        if end >= total_pts || end < start {
            break;
        }
        let mut pts = Vec::with_capacity(end - start + 1);
        for i in start..=end {
            pts.push(OutlinePoint {
                x: xs[i] as f32,
                y: ys[i] as f32,
                on_curve: (flags[i] & 0x01) != 0,
            });
        }
        contours.push(pts);
        start = end + 1;
    }
    contours
}

fn parse_cmap(cmap: &[u8]) -> Result<HashMap<u32, u16>, RenderError> {
    let mut map = HashMap::new();
    if cmap.len() < 4 {
        return Ok(map);
    }
    let num_tables = read_u16_be(cmap, 2)? as usize;
    let mut best_off: Option<usize> = None;
    let mut best_rank = 0u8;

    for i in 0..num_tables {
        let rec = 4 + i * 8;
        if rec + 8 > cmap.len() {
            break;
        }
        let platform = read_u16_be(cmap, rec)?;
        let encoding = read_u16_be(cmap, rec + 2)?;
        let offset = read_u32_be(cmap, rec + 4)? as usize;
        let rank = match (platform, encoding) {
            (3, 10) => 4, // Windows Unicode full
            (0, 4) | (0, 3) => 3,
            (3, 1) => 2, // Windows Unicode BMP
            (0, _) => 1,
            _ => 0,
        };
        if rank > best_rank && offset + 2 <= cmap.len() {
            best_rank = rank;
            best_off = Some(offset);
        }
    }

    let Some(off) = best_off else {
        return Ok(map);
    };
    let format = read_u16_be(cmap, off)?;
    if format == 4 && off + 14 <= cmap.len() {
        let seg_count = (read_u16_be(cmap, off + 6)? / 2) as usize;
        let end_codes = off + 14;
        let start_codes = end_codes + seg_count * 2 + 2;
        let id_deltas = start_codes + seg_count * 2;
        let id_range_offsets = id_deltas + seg_count * 2;
        for s in 0..seg_count {
            let Ok(end_c) = read_u16_be(cmap, end_codes + s * 2) else { break };
            let Ok(start_c) = read_u16_be(cmap, start_codes + s * 2) else { break };
            let Ok(id_delta) = read_i16_be(cmap, id_deltas + s * 2) else { break };
            let Ok(range_off) = read_u16_be(cmap, id_range_offsets + s * 2) else { break };
            if start_c == 0xffff && end_c == 0xffff {
                break;
            }
            for code in start_c..=end_c {
                let gid = if range_off == 0 {
                    (code as i32 + id_delta as i32) as u16
                } else {
                    let gpos = id_range_offsets + s * 2 + range_off as usize + (code - start_c) as usize * 2;
                    let raw = read_u16_be(cmap, gpos).unwrap_or(0);
                    if raw == 0 {
                        0
                    } else {
                        (raw as i32 + id_delta as i32) as u16
                    }
                };
                if gid != 0 {
                    map.insert(code as u32, gid);
                }
            }
        }
    } else if format == 12 && off + 16 <= cmap.len() {
        let num_groups = read_u32_be(cmap, off + 12)? as usize;
        for g in 0..num_groups {
            let gpos = off + 16 + g * 12;
            if gpos + 12 > cmap.len() {
                break;
            }
            let start_c = read_u32_be(cmap, gpos)?;
            let end_c = read_u32_be(cmap, gpos + 4)?;
            let start_gid = read_u32_be(cmap, gpos + 8)?;
            if end_c.saturating_sub(start_c) > 65536 {
                continue;
            }
            for code in start_c..=end_c {
                let gid = (start_gid + (code - start_c)) as u16;
                if gid != 0 {
                    map.insert(code, gid);
                }
            }
        }
    }

    Ok(map)
}

fn parse_font_family_name(name_table: &[u8]) -> Option<String> {
    if name_table.len() < 6 {
        return None;
    }
    let count = read_u16_be(name_table, 2).ok()? as usize;
    let str_off = read_u16_be(name_table, 4).ok()? as usize;
    for i in 0..count {
        let rec = 6 + i * 12;
        if rec + 12 > name_table.len() {
            break;
        }
        let platform = read_u16_be(name_table, rec).ok()?;
        let name_id = read_u16_be(name_table, rec + 6).ok()?;
        let len = read_u16_be(name_table, rec + 8).ok()? as usize;
        let off = read_u16_be(name_table, rec + 10).ok()? as usize;
        if name_id != 1 || str_off + off + len > name_table.len() {
            continue;
        }
        let slice = &name_table[str_off + off..str_off + off + len];
        if platform == 3 || platform == 0 {
            let units: Vec<u16> = slice
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            if let Ok(s) = String::from_utf16(&units) {
                return Some(s);
            }
        } else if platform == 1 {
            return Some(String::from_utf8_lossy(slice).into_owned());
        }
    }
    None
}

fn read_u16_be(buf: &[u8], off: usize) -> Result<u16, RenderError> {
    let b = buf
        .get(off..off + 2)
        .ok_or_else(|| RenderError::InvalidFont("unexpected EOF reading u16".to_string()))?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn read_i16_be(buf: &[u8], off: usize) -> Result<i16, RenderError> {
    Ok(read_u16_be(buf, off)? as i16)
}

fn read_u32_be(buf: &[u8], off: usize) -> Result<u32, RenderError> {
    let b = buf
        .get(off..off + 4)
        .ok_or_else(|| RenderError::InvalidFont("unexpected EOF reading u32".to_string()))?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Rasterize a styled and animated text overlay into a transparent linear `RgbaImageF32`.
pub fn render_text_overlay(
    width: u32,
    height: u32,
    params: &TextOverlayParams,
    font: &FontFace,
) -> RgbaImageF32 {
    let mut canvas = RgbaImageF32::new(width, height);
    if params.text.is_empty() || width == 0 || height == 0 {
        return canvas;
    }

    let anim = evaluate_text_animation(params);
    let eff_opacity = (params.opacity * anim.opacity_mult).clamp(0.0, 1.0);
    if eff_opacity <= 1e-4 {
        return canvas;
    }

    let font_size = (params.font_size_px * anim.scale).max(4.0);
    let line_h = font_size * params.line_height_mult.max(0.8);

    // Apply Typewriter character limit while keeping line structure.
    let truncated: String = params.text.chars().take(anim.visible_chars).collect();
    if truncated.is_empty() {
        return canvas;
    }

    let lines: Vec<&str> = truncated.split('\n').collect();
    let mut laid_out_lines: Vec<(f32, Vec<(f32, RasterGlyph)>)> = Vec::with_capacity(lines.len());
    let mut max_line_w = 0.0f32;

    for line in &lines {
        let mut cursor_x = 0.0f32;
        let mut glyphs = Vec::with_capacity(line.chars().count());
        for (idx, ch) in line.chars().enumerate() {
            let g = font.rasterize_glyph(ch, font_size);
            let adv = g.advance_px;
            glyphs.push((cursor_x, g));
            cursor_x += adv;
            if idx + 1 < line.chars().count() {
                cursor_x += params.letter_spacing_px;
            }
        }
        max_line_w = max_line_w.max(cursor_x);
        laid_out_lines.push((cursor_x, glyphs));
    }

    let block_h = lines.len() as f32 * line_h;
    let cx = params.center_x * width as f32 + anim.offset_x_px;
    let cy = params.center_y * height as f32 + anim.offset_y_px;
    let block_top = cy - block_h * 0.5;

    // Build glyph alpha mask for fill/stroke/shadow.
    let mut glyph_mask = vec![0.0f32; (width * height) as usize];
    let mut min_px = width as i32;
    let mut max_px = 0i32;
    let mut min_py = height as i32;
    let mut max_py = 0i32;

    for (line_idx, (line_w, glyphs)) in laid_out_lines.iter().enumerate() {
        let line_x = cx - line_w * 0.5;
        let line_y = block_top + line_idx as f32 * line_h;
        for (gx_off, g) in glyphs {
            for gy in 0..g.height {
                for gx in 0..g.width {
                    let a = g.alpha[(gy * g.width + gx) as usize];
                    if a <= 1e-4 {
                        continue;
                    }
                    let tx = (line_x + gx_off).round() as i32 + g.bearing_x + gx as i32;
                    let ty = line_y.round() as i32 + g.bearing_y + gy as i32;
                    if tx >= 0 && tx < width as i32 && ty >= 0 && ty < height as i32 {
                        let dst = &mut glyph_mask[(ty as u32 * width + tx as u32) as usize];
                        *dst = (*dst + a * (1.0 - *dst)).clamp(0.0, 1.0);
                        min_px = min_px.min(tx);
                        max_px = max_px.max(tx);
                        min_py = min_py.min(ty);
                        max_py = max_py.max(ty);
                    }
                }
            }
        }
    }

    // 1. Rounded background pill behind text block.
    if let Some(bg) = params.background {
        let pad_x = bg.padding_x.max(0.0);
        let pad_y = bg.padding_y.max(0.0);
        let half_w = max_line_w * 0.5 + pad_x;
        let half_h = block_h * 0.5 + pad_y;
        let rad = bg.corner_radius.max(0.0).min(half_w.min(half_h));
        let x0 = (cx - half_w - 1.0).floor().max(0.0) as u32;
        let x1 = (cx + half_w + 1.0).ceil().min(width as f32) as u32;
        let y0 = (cy - half_h - 1.0).floor().max(0.0) as u32;
        let y1 = (cy + half_h + 1.0).ceil().min(height as f32) as u32;
        for py in y0..y1 {
            for px in x0..x1 {
                let qx = (px as f32 - cx).abs() - half_w + rad;
                let qy = (py as f32 - cy).abs() - half_h + rad;
                let dist = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    blend_over_px(&mut canvas, px, py, bg.color, cov * bg.color[3] * eff_opacity);
                }
            }
        }
    }

    // 2. Drop shadow.
    if let Some(sh) = params.shadow {
        let ox = sh.offset_x.round() as i32;
        let oy = sh.offset_y.round() as i32;
        let blur_r = sh.blur_px.round().clamp(0.0, 6.0) as i32;
        for py in 0..height as i32 {
            for px in 0..width as i32 {
                let sx = px - ox;
                let sy = py - oy;
                let mut acc = 0.0f32;
                let mut cnt = 0.0f32;
                if blur_r == 0 {
                    if sx >= 0 && sx < width as i32 && sy >= 0 && sy < height as i32 {
                        acc = glyph_mask[(sy as u32 * width + sx as u32) as usize];
                    }
                    cnt = 1.0;
                } else {
                    for dy in -blur_r..=blur_r {
                        for dx in -blur_r..=blur_r {
                            let nx = sx + dx;
                            let ny = sy + dy;
                            if nx >= 0 && nx < width as i32 && ny >= 0 && ny < height as i32 {
                                acc += glyph_mask[(ny as u32 * width + nx as u32) as usize];
                            }
                            cnt += 1.0;
                        }
                    }
                }
                let a = (acc / cnt) * sh.color[3] * eff_opacity;
                if a > 1e-4 {
                    blend_over_px(&mut canvas, px as u32, py as u32, sh.color, a);
                }
            }
        }
    }

    // 3. Outline stroke (morphological dilation around glyph mask).
    if let Some(st) = params.stroke {
        let r = st.width_px.max(0.5);
        let ri = r.ceil() as i32;
        let r_sq = r * r;
        let y_start = (min_py - ri).max(0);
        let y_end = (max_py + ri + 1).min(height as i32);
        let x_start = (min_px - ri).max(0);
        let x_end = (max_px + ri + 1).min(width as i32);
        for py in y_start..y_end {
            for px in x_start..x_end {
                let mut max_a = 0.0f32;
                for dy in -ri..=ri {
                    for dx in -ri..=ri {
                        if (dx * dx + dy * dy) as f32 > r_sq {
                            continue;
                        }
                        let nx = px + dx;
                        let ny = py + dy;
                        if nx >= 0 && nx < width as i32 && ny >= 0 && ny < height as i32 {
                            max_a = max_a.max(glyph_mask[(ny as u32 * width + nx as u32) as usize]);
                        }
                    }
                }
                if max_a > 1e-4 {
                    blend_over_px(
                        &mut canvas,
                        px as u32,
                        py as u32,
                        st.color,
                        max_a * st.color[3] * eff_opacity,
                    );
                }
            }
        }
    }

    // 4. Solid or linear gradient fill.
    let grad_span = max_line_w.max(block_h).max(1.0);
    for py in 0..height {
        for px in 0..width {
            let a = glyph_mask[(py * width + px) as usize];
            if a <= 1e-4 {
                continue;
            }
            let fill_color = match params.fill {
                TextFill::Solid(c) => c,
                TextFill::LinearGradient {
                    start,
                    end,
                    angle_rad,
                } => {
                    let dx = px as f32 - cx;
                    let dy = py as f32 - cy;
                    let proj = (dx * angle_rad.cos() + dy * angle_rad.sin()) / grad_span + 0.5;
                    let t = proj.clamp(0.0, 1.0);
                    [
                        start[0] * (1.0 - t) + end[0] * t,
                        start[1] * (1.0 - t) + end[1] * t,
                        start[2] * (1.0 - t) + end[2] * t,
                        start[3] * (1.0 - t) + end[3] * t,
                    ]
                }
            };
            blend_over_px(&mut canvas, px, py, fill_color, a * fill_color[3] * eff_opacity);
        }
    }

    canvas
}

#[inline]
fn blend_over_px(canvas: &mut RgbaImageF32, x: u32, y: u32, src: [f32; 4], src_a: f32) {
    let a = src_a.clamp(0.0, 1.0);
    let dst = canvas.get(x, y);
    let out_a = a + dst[3] * (1.0 - a);
    let out_rgb = if out_a > 1e-6 {
        [
            (src[0] * a + dst[0] * dst[3] * (1.0 - a)) / out_a,
            (src[1] * a + dst[1] * dst[3] * (1.0 - a)) / out_a,
            (src[2] * a + dst[2] * dst[3] * (1.0 - a)) / out_a,
        ]
    } else {
        [0.0; 3]
    };
    canvas.set(x, y, [out_rgb[0], out_rgb[1], out_rgb[2], out_a]);
}

/// Crisp embedded 5×7 bitmap glyph fallback supporting ASCII printable and Russian Cyrillic.
fn rasterize_fallback_glyph(ch: char, font_size_px: f32) -> RasterGlyph {
    let scale = (font_size_px / 7.0).max(1.0);
    let gw = (5.0 * scale).round().max(1.0) as u32;
    let gh = (7.0 * scale).round().max(1.0) as u32;
    let advance_px = 6.0 * scale;

    if ch == ' ' {
        return RasterGlyph {
            width: 0,
            height: 0,
            advance_px: 4.0 * scale,
            bearing_x: 0,
            bearing_y: 0,
            alpha: Vec::new(),
        };
    }

    let bitmap = glyph_5x7_rows(ch);
    let mut alpha = vec![0.0f32; (gw * gh) as usize];
    for y in 0..gh {
        let sy = ((y as f32 / gh as f32) * 7.0).floor().min(6.0) as usize;
        let row = bitmap[sy];
        for x in 0..gw {
            let sx = ((x as f32 / gw as f32) * 5.0).floor().min(4.0) as usize;
            if ((row >> (4 - sx)) & 1) != 0 {
                alpha[(y * gw + x) as usize] = 1.0;
            }
        }
    }

    RasterGlyph {
        width: gw,
        height: gh,
        advance_px,
        bearing_x: 0,
        bearing_y: 0,
        alpha,
    }
}

/// 5-column × 7-row bitmask font covering ASCII, digits, punctuation, and Cyrillic uppercase/lowercase.
fn glyph_5x7_rows(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' | 'А' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' | 'В' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' | 'С' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' | 'Е' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'Ё' | 'ё' => [0b01010, 0b11111, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' | 'Н' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' | 'К' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' | 'М' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' | 'О' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' | 'Р' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' | 'Т' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' | 'Х' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        // Distinct Cyrillic letters (both upper and lower)
        'Б' | 'б' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b11110],
        'Г' | 'г' => [0b11111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000],
        'Д' | 'д' => [0b01110, 0b01010, 0b01010, 0b01010, 0b01010, 0b11111, 0b10001],
        'Ж' | 'ж' => [0b10101, 0b10101, 0b01110, 0b00100, 0b01110, 0b10101, 0b10101],
        'З' | 'з' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110],
        'И' | 'и' => [0b10001, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b10001],
        'Й' | 'й' => [0b01010, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b10001],
        'Л' | 'л' => [0b00111, 0b01001, 0b01001, 0b01001, 0b01001, 0b10001, 0b10001],
        'П' | 'п' => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001],
        'У' | 'у' => [0b10001, 0b10001, 0b01001, 0b00111, 0b00001, 0b10001, 0b01110],
        'Ф' | 'ф' => [0b00100, 0b01110, 0b10101, 0b10101, 0b01110, 0b00100, 0b00100],
        'Ц' | 'ц' => [0b10010, 0b10010, 0b10010, 0b10010, 0b10010, 0b11111, 0b00001],
        'Ч' | 'ч' => [0b10001, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b00001],
        'Ш' | 'ш' => [0b10101, 0b10101, 0b10101, 0b10101, 0b10101, 0b10101, 0b11111],
        'Щ' | 'щ' => [0b10101, 0b10101, 0b10101, 0b10101, 0b10101, 0b11111, 0b00001],
        'Ъ' | 'ъ' => [0b11000, 0b01000, 0b01000, 0b01110, 0b01001, 0b01001, 0b01110],
        'Ы' | 'ы' => [0b10001, 0b10001, 0b10001, 0b11001, 0b10101, 0b10101, 0b11001],
        'Ь' | 'ь' => [0b10000, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b11110],
        'Э' | 'э' => [0b01110, 0b10001, 0b00001, 0b00111, 0b00001, 0b10001, 0b01110],
        'Ю' | 'ю' => [0b10010, 0b10101, 0b10101, 0b11101, 0b10101, 0b10101, 0b10010],
        'Я' | 'я' => [0b01111, 0b10001, 0b10001, 0b01111, 0b00101, 0b01001, 0b10001],
        // Lowercase Cyrillic aliases that differ from ASCII uppercase
        'а' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'в' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'е' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'к' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'м' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'н' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'о' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'р' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'с' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'т' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'х' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        // Digits
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        // Punctuation
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        ';' => [0b00000, 0b01100, 0b01100, 0b00000, 0b00100, 0b00100, 0b01000],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0b00000, 0b00100],
        '-' | '–' | '—' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        '•' | '°' => [0b00000, 0b01100, 0b01100, 0b00000, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '\'' => [0b00100, 0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000],
        '"' => [0b01010, 0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}

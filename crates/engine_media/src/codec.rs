use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use symphonia::core::audio::{AudioBufferRef, Signal};
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::{MediaError, MediaResult};

/// Pixel format carried by a decoded [`VideoFrame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PixelFormat {
    /// Interleaved 8-bit sRGB RGBA (`width * height * 4` bytes).
    Rgba8,
    /// Semi-planar 4:2:0 YUV (Y plane `w*h` + interleaved UV plane `w*h/2`).
    Nv12,
    /// Interleaved 16-bit IEEE-754 half-float linear RGBA (`width * height * 8` bytes).
    LinearF16,
}

impl PixelFormat {
    /// Returns the expected buffer byte length for the given dimensions.
    pub fn expected_byte_len(self, width: u32, height: u32) -> MediaResult<usize> {
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| MediaError::InvalidFrame("frame dimensions overflow".into()))?;
        match self {
            Self::Rgba8 => pixels
                .checked_mul(4)
                .ok_or_else(|| MediaError::InvalidFrame("RGBA8 byte size overflow".into())),
            Self::Nv12 => {
                if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
                    return Err(MediaError::InvalidFrame(
                        "NV12 requires even width and height".into(),
                    ));
                }
                pixels
                    .checked_add(pixels / 2)
                    .ok_or_else(|| MediaError::InvalidFrame("NV12 byte size overflow".into()))
            }
            Self::LinearF16 => pixels
                .checked_mul(8)
                .ok_or_else(|| MediaError::InvalidFrame("LinearF16 byte size overflow".into())),
        }
    }
}

/// Decoded video frame supporting RGBA8, NV12, and LinearF16 payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub pts_us: i64,
    pub format: PixelFormat,
    pub data: Vec<u8>,
}

impl VideoFrame {
    /// Constructs a validated frame in the given pixel format.
    pub fn new(
        width: u32,
        height: u32,
        pts_us: i64,
        format: PixelFormat,
        data: Vec<u8>,
    ) -> MediaResult<Self> {
        if width == 0 || height == 0 {
            return Err(MediaError::InvalidFrame(
                "frame width and height must be > 0".into(),
            ));
        }
        let expected = format.expected_byte_len(width, height)?;
        if data.len() != expected {
            return Err(MediaError::InvalidFrame(format!(
                "expected {expected} bytes for {format:?} {width}x{height}, got {}",
                data.len()
            )));
        }
        Ok(Self {
            width,
            height,
            pts_us,
            format,
            data,
        })
    }

    /// Constructs a validated RGBA8 frame.
    pub fn new_rgba8(width: u32, height: u32, pts_us: i64, data: Vec<u8>) -> MediaResult<Self> {
        Self::new(width, height, pts_us, PixelFormat::Rgba8, data)
    }

    /// Constructs a validated NV12 frame.
    pub fn new_nv12(width: u32, height: u32, pts_us: i64, data: Vec<u8>) -> MediaResult<Self> {
        Self::new(width, height, pts_us, PixelFormat::Nv12, data)
    }

    /// Constructs a validated LinearF16 frame.
    pub fn new_linear_f16(
        width: u32,
        height: u32,
        pts_us: i64,
        data: Vec<u8>,
    ) -> MediaResult<Self> {
        Self::new(width, height, pts_us, PixelFormat::LinearF16, data)
    }

    /// Constructs a tightly packed `Rgba8` frame from a strided source buffer.
    pub fn from_rgba8_strided(
        width: u32,
        height: u32,
        row_stride: usize,
        pts_us: i64,
        data: &[u8],
    ) -> MediaResult<Self> {
        if width == 0 || height == 0 {
            return Err(MediaError::InvalidFrame(
                "frame width and height must be > 0".into(),
            ));
        }
        let w = width as usize;
        let h = height as usize;
        let row_bytes = w
            .checked_mul(4)
            .ok_or_else(|| MediaError::InvalidFrame("RGBA8 row bytes overflow".into()))?;
        let required = required_strided_plane_len(row_bytes, h, row_stride, "RGBA8")?;
        if data.len() < required {
            return Err(MediaError::InvalidFrame(format!(
                "strided RGBA8 buffer too small: need at least {required} bytes, got {}",
                data.len()
            )));
        }

        let total = row_bytes
            .checked_mul(h)
            .ok_or_else(|| MediaError::InvalidFrame("RGBA8 byte size overflow".into()))?;
        let mut packed = Vec::with_capacity(total);
        for y in 0..h {
            let start = y * row_stride;
            packed.extend_from_slice(&data[start..start + row_bytes]);
        }
        Self::new_rgba8(width, height, pts_us, packed)
    }

    /// Constructs a tightly packed `Nv12` frame from separate strided Y and interleaved UV planes.
    pub fn from_nv12_strided(
        width: u32,
        height: u32,
        y_stride: usize,
        uv_stride: usize,
        pts_us: i64,
        y_plane: &[u8],
        uv_plane: &[u8],
    ) -> MediaResult<Self> {
        if width == 0 || height == 0 {
            return Err(MediaError::InvalidFrame(
                "frame width and height must be > 0".into(),
            ));
        }
        if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(MediaError::InvalidFrame(
                "NV12 requires even width and height".into(),
            ));
        }
        let w = width as usize;
        let h = height as usize;
        let uv_h = h / 2;

        let req_y = required_strided_plane_len(w, h, y_stride, "NV12 Y")?;
        if y_plane.len() < req_y {
            return Err(MediaError::InvalidFrame(format!(
                "strided NV12 Y plane too small: need at least {req_y} bytes, got {}",
                y_plane.len()
            )));
        }
        let req_uv = required_strided_plane_len(w, uv_h, uv_stride, "NV12 UV")?;
        if uv_plane.len() < req_uv {
            return Err(MediaError::InvalidFrame(format!(
                "strided NV12 UV plane too small: need at least {req_uv} bytes, got {}",
                uv_plane.len()
            )));
        }

        let total = PixelFormat::Nv12.expected_byte_len(width, height)?;
        let mut packed = Vec::with_capacity(total);
        for y in 0..h {
            let start = y * y_stride;
            packed.extend_from_slice(&y_plane[start..start + w]);
        }
        for y in 0..uv_h {
            let start = y * uv_stride;
            packed.extend_from_slice(&uv_plane[start..start + w]);
        }
        Self::new_nv12(width, height, pts_us, packed)
    }

    /// Converts strided planar YUV420p (`Y`, `U`, `V` planes) into a compact `PixelFormat::Nv12` frame.
    #[allow(clippy::too_many_arguments)]
    pub fn from_yuv420p_strided(
        width: u32,
        height: u32,
        y_stride: usize,
        u_stride: usize,
        v_stride: usize,
        pts_us: i64,
        y_plane: &[u8],
        u_plane: &[u8],
        v_plane: &[u8],
    ) -> MediaResult<Self> {
        if width == 0 || height == 0 {
            return Err(MediaError::InvalidFrame(
                "frame width and height must be > 0".into(),
            ));
        }
        if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(MediaError::InvalidFrame(
                "YUV420p requires even width and height".into(),
            ));
        }
        let w = width as usize;
        let h = height as usize;
        let chroma_w = w / 2;
        let chroma_h = h / 2;

        let req_y = required_strided_plane_len(w, h, y_stride, "YUV420p Y")?;
        if y_plane.len() < req_y {
            return Err(MediaError::InvalidFrame(format!(
                "strided YUV420p Y plane too small: need at least {req_y} bytes, got {}",
                y_plane.len()
            )));
        }
        let req_u = required_strided_plane_len(chroma_w, chroma_h, u_stride, "YUV420p U")?;
        if u_plane.len() < req_u {
            return Err(MediaError::InvalidFrame(format!(
                "strided YUV420p U plane too small: need at least {req_u} bytes, got {}",
                u_plane.len()
            )));
        }
        let req_v = required_strided_plane_len(chroma_w, chroma_h, v_stride, "YUV420p V")?;
        if v_plane.len() < req_v {
            return Err(MediaError::InvalidFrame(format!(
                "strided YUV420p V plane too small: need at least {req_v} bytes, got {}",
                v_plane.len()
            )));
        }

        let total = PixelFormat::Nv12.expected_byte_len(width, height)?;
        let mut packed = Vec::with_capacity(total);
        for y in 0..h {
            let start = y * y_stride;
            packed.extend_from_slice(&y_plane[start..start + w]);
        }
        for y in 0..chroma_h {
            let u_start = y * u_stride;
            let v_start = y * v_stride;
            for x in 0..chroma_w {
                packed.push(u_plane[u_start + x]);
                packed.push(v_plane[v_start + x]);
            }
        }
        Self::new_nv12(width, height, pts_us, packed)
    }

    /// Size of the raw pixel payload in bytes.
    pub fn byte_len(&self) -> usize {
        self.data.len()
    }

    /// Converts this frame into an `Rgba8` frame (BT.709 matrix for NV12, sRGB OETF for LinearF16).
    pub fn to_rgba8(&self) -> MediaResult<Self> {
        match self.format {
            PixelFormat::Rgba8 => Ok(self.clone()),
            PixelFormat::Nv12 => {
                let w = self.width as usize;
                let h = self.height as usize;
                let y_plane_len = w * h;
                let mut out = vec![0u8; y_plane_len * 4];
                let y_plane = &self.data[..y_plane_len];
                let uv_plane = &self.data[y_plane_len..];

                for y in 0..h {
                    let uv_row = (y / 2) * w;
                    for x in 0..w {
                        let y_val = y_plane[y * w + x] as f32;
                        let uv_idx = uv_row + (x & !1);
                        let cb = uv_plane[uv_idx] as f32 - 128.0;
                        let cr = uv_plane[uv_idx + 1] as f32 - 128.0;

                        // Limited-range BT.709 YCbCr -> RGB
                        let c = (y_val - 16.0).max(0.0) * 1.164_383_5;
                        let r = (c + 1.792_741_1 * cr).clamp(0.0, 255.0) as u8;
                        let g = (c - 0.213_248_6 * cb - 0.532_909_3 * cr).clamp(0.0, 255.0) as u8;
                        let b = (c + 2.112_401_8 * cb).clamp(0.0, 255.0) as u8;

                        let dst = (y * w + x) * 4;
                        out[dst] = r;
                        out[dst + 1] = g;
                        out[dst + 2] = b;
                        out[dst + 3] = 255;
                    }
                }
                Self::new_rgba8(self.width, self.height, self.pts_us, out)
            }
            PixelFormat::LinearF16 => {
                let count = (self.width as usize) * (self.height as usize);
                let mut out = vec![0u8; count * 4];
                for i in 0..count {
                    let base = i * 8;
                    let r = f16_to_f32(u16::from_le_bytes([self.data[base], self.data[base + 1]]));
                    let g =
                        f16_to_f32(u16::from_le_bytes([self.data[base + 2], self.data[base + 3]]));
                    let b =
                        f16_to_f32(u16::from_le_bytes([self.data[base + 4], self.data[base + 5]]));
                    let a =
                        f16_to_f32(u16::from_le_bytes([self.data[base + 6], self.data[base + 7]]));

                    let dst = i * 4;
                    out[dst] = linear_to_srgb_u8(r);
                    out[dst + 1] = linear_to_srgb_u8(g);
                    out[dst + 2] = linear_to_srgb_u8(b);
                    out[dst + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                Self::new_rgba8(self.width, self.height, self.pts_us, out)
            }
        }
    }

    /// Downscales this frame to fit within `(max_width, max_height)` preserving aspect ratio.
    /// Converts to `Rgba8` if not already in that format.
    pub fn downscale_rgba(&self, max_width: u32, max_height: u32) -> MediaResult<Self> {
        if max_width == 0 || max_height == 0 {
            return Err(MediaError::InvalidFrame(
                "target downscale dimensions must be > 0".into(),
            ));
        }
        let rgba = self.to_rgba8()?;
        let (dst_w, dst_h) = fit_dimensions(rgba.width, rgba.height, max_width, max_height);
        if dst_w == rgba.width && dst_h == rgba.height {
            return Ok(rgba);
        }

        let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
        let src_w = rgba.width as usize;
        let src_h = rgba.height as usize;

        for dy in 0..dst_h as usize {
            let sy0 = (dy * src_h) / dst_h as usize;
            let sy1 = (((dy + 1) * src_h) / dst_h as usize)
                .max(sy0 + 1)
                .min(src_h);
            for dx in 0..dst_w as usize {
                let sx0 = (dx * src_w) / dst_w as usize;
                let sx1 = (((dx + 1) * src_w) / dst_w as usize)
                    .max(sx0 + 1)
                    .min(src_w);

                let mut acc = [0u64; 4];
                let mut count = 0u64;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let sidx = (sy * src_w + sx) * 4;
                        acc[0] += rgba.data[sidx] as u64;
                        acc[1] += rgba.data[sidx + 1] as u64;
                        acc[2] += rgba.data[sidx + 2] as u64;
                        acc[3] += rgba.data[sidx + 3] as u64;
                        count += 1;
                    }
                }
                let didx = (dy * dst_w as usize + dx) * 4;
                out[didx] = (acc[0] / count) as u8;
                out[didx + 1] = (acc[1] / count) as u8;
                out[didx + 2] = (acc[2] / count) as u8;
                out[didx + 3] = (acc[3] / count) as u8;
            }
        }

        Self::new_rgba8(dst_w, dst_h, self.pts_us, out)
    }
}

/// Computes minimum required buffer length for a strided 2D image plane.
/// Accepts either stride-padded last rows (`rows * stride`) or tight last rows (`(rows - 1) * stride + row_bytes`).
fn required_strided_plane_len(
    row_bytes: usize,
    rows: usize,
    stride: usize,
    label: &str,
) -> MediaResult<usize> {
    if rows == 0 {
        return Err(MediaError::InvalidFrame(format!(
            "{label} plane row count must be > 0"
        )));
    }
    if stride < row_bytes {
        return Err(MediaError::InvalidFrame(format!(
            "{label} stride ({stride}) is smaller than row width in bytes ({row_bytes})"
        )));
    }
    let full_rows = rows.saturating_sub(1);
    full_rows
        .checked_mul(stride)
        .and_then(|offset| offset.checked_add(row_bytes))
        .ok_or_else(|| MediaError::InvalidFrame(format!("{label} plane size overflow")))
}

/// Computes integer dimensions fitting within `(max_w, max_h)` while preserving aspect ratio.
pub fn fit_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 {
        return (src_w.max(1), src_h.max(1));
    }
    if src_w <= max_w && src_h <= max_h {
        return (src_w, src_h);
    }
    let scale_w = max_w as f64 / src_w as f64;
    let scale_h = max_h as f64 / src_h as f64;
    let scale = scale_w.min(scale_h);
    let w = (src_w as f64 * scale).round().max(1.0) as u32;
    let h = (src_h as f64 * scale).round().max(1.0) as u32;
    (w.min(max_w), h.min(max_h))
}

/// Interleaved floating-point PCM audio buffer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: u16,
    pub pts_us: i64,
    pub samples: Vec<f32>,
}

impl AudioBuffer {
    pub fn new(sample_rate: u32, channels: u16, pts_us: i64, samples: Vec<f32>) -> Self {
        Self {
            sample_rate,
            channels,
            pts_us,
            samples,
        }
    }

    pub fn frame_count(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    pub fn duration_us(&self) -> i64 {
        if self.sample_rate == 0 || self.channels == 0 {
            return 0;
        }
        ((self.frame_count() as i128 * 1_000_000) / self.sample_rate as i128) as i64
    }
}

/// Probed metadata describing a video or audio container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaProbe {
    pub duration_us: i64,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub has_audio: bool,
    pub codec_name: String,
    pub bitrate_bps: u64,
}

impl MediaProbe {
    /// Returns floating-point frame rate, or `0.0` if `fps_den == 0`.
    pub fn fps(&self) -> f64 {
        if self.fps_den == 0 {
            0.0
        } else {
            self.fps_num as f64 / self.fps_den as f64
        }
    }
}

/// Hardware or software video decoder interface.
pub trait VideoDecoder: Send + Sync {
    fn probe(&self) -> &MediaProbe;
    fn decode_frame(&mut self, pts_us: i64) -> MediaResult<VideoFrame>;
    fn decode_next(&mut self) -> MediaResult<Option<VideoFrame>>;
    fn seek(&mut self, pts_us: i64) -> MediaResult<()>;
}

/// Hardware or software video/audio encoder interface.
pub trait VideoEncoder: Send + Sync {
    fn encode_frame(&mut self, frame: &VideoFrame) -> MediaResult<()>;
    fn encode_audio(&mut self, audio: &AudioBuffer) -> MediaResult<()>;
    fn finish(&mut self) -> MediaResult<()>;
}

/// Audio decoder interface producing interleaved float32 PCM samples.
pub trait AudioDecoder: Send + Sync {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn duration_us(&self) -> i64;
    fn decode_all(&mut self) -> MediaResult<AudioBuffer>;
    fn decode_range(&mut self, start_us: i64, end_us: i64) -> MediaResult<AudioBuffer>;
}

/// Platform backend identifier for zero-copy native codec hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CodecBackendKind {
    /// Android `MediaCodec` hardware codec bridge.
    AndroidMediaCodec,
    /// Apple `VideoToolbox` hardware codec bridge.
    IosVideoToolbox,
    /// FFmpeg external fallback adapter (feature `ffmpeg-fallback`).
    FfmpegFallback,
    /// Built-in pure-Rust software implementation.
    Software,
}

/// Parameters passed to a native video encoder factory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub codec_name: String,
    pub video_bitrate_bps: u64,
    pub audio_bitrate_bps: u64,
    pub output_path: String,
}

/// Factory callback type for native hardware decoders (zero-copy bridge hook).
pub type NativeDecoderFactory =
    Arc<dyn Fn(&Path) -> MediaResult<Box<dyn VideoDecoder>> + Send + Sync>;

/// Factory callback type for native hardware encoders (zero-copy bridge hook).
pub type NativeEncoderFactory =
    Arc<dyn Fn(&EncoderConfig) -> MediaResult<Box<dyn VideoEncoder>> + Send + Sync>;

struct RegisteredDecoder {
    backend: CodecBackendKind,
    factory: NativeDecoderFactory,
}

struct RegisteredEncoder {
    backend: CodecBackendKind,
    factory: NativeEncoderFactory,
}

/// Thread-safe registry allowing Android `MediaCodec` and iOS `VideoToolbox` bridges
/// to register zero-copy hardware decode/encode handlers at runtime.
#[derive(Default)]
pub struct NativeCodecRegistry {
    decoders: RwLock<HashMap<String, RegisteredDecoder>>,
    encoders: RwLock<HashMap<String, RegisteredEncoder>>,
}

impl NativeCodecRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a decoder factory for a normalized codec name (e.g. `"h264"`, `"hevc"`).
    pub fn register_decoder(
        &self,
        codec_name: &str,
        backend: CodecBackendKind,
        factory: NativeDecoderFactory,
    ) {
        let key = normalize_codec_key(codec_name);
        self.decoders
            .write()
            .insert(key, RegisteredDecoder { backend, factory });
    }

    /// Registers an encoder factory for a normalized codec name (e.g. `"h264"`, `"h265"`).
    pub fn register_encoder(
        &self,
        codec_name: &str,
        backend: CodecBackendKind,
        factory: NativeEncoderFactory,
    ) {
        let key = normalize_codec_key(codec_name);
        self.encoders
            .write()
            .insert(key, RegisteredEncoder { backend, factory });
    }

    /// Removes a previously registered decoder hook.
    pub fn unregister_decoder(&self, codec_name: &str) -> bool {
        let key = normalize_codec_key(codec_name);
        self.decoders.write().remove(&key).is_some()
    }

    /// Removes a previously registered encoder hook.
    pub fn unregister_encoder(&self, codec_name: &str) -> bool {
        let key = normalize_codec_key(codec_name);
        self.encoders.write().remove(&key).is_some()
    }

    /// Returns the backend registered for decoding `codec_name`, if any.
    pub fn decoder_backend(&self, codec_name: &str) -> Option<CodecBackendKind> {
        let key = normalize_codec_key(codec_name);
        self.decoders.read().get(&key).map(|e| e.backend)
    }

    /// Returns the backend registered for encoding `codec_name`, if any.
    pub fn encoder_backend(&self, codec_name: &str) -> Option<CodecBackendKind> {
        let key = normalize_codec_key(codec_name);
        self.encoders.read().get(&key).map(|e| e.backend)
    }

    /// Creates a decoder via the registered native bridge for `codec_name`.
    pub fn create_decoder(
        &self,
        codec_name: &str,
        path: &Path,
    ) -> MediaResult<Box<dyn VideoDecoder>> {
        let key = normalize_codec_key(codec_name);
        let factory = self
            .decoders
            .read()
            .get(&key)
            .map(|e| Arc::clone(&e.factory))
            .ok_or_else(|| {
                MediaError::UnsupportedCodec(format!(
                    "no native decoder registered for codec '{codec_name}'"
                ))
            })?;
        factory(path)
    }

    /// Creates an encoder via the registered native bridge for `config.codec_name`.
    pub fn create_encoder(&self, config: &EncoderConfig) -> MediaResult<Box<dyn VideoEncoder>> {
        let key = normalize_codec_key(&config.codec_name);
        let factory = self
            .encoders
            .read()
            .get(&key)
            .map(|e| Arc::clone(&e.factory))
            .ok_or_else(|| {
                MediaError::UnsupportedCodec(format!(
                    "no native encoder registered for codec '{}'",
                    config.codec_name
                ))
            })?;
        factory(config)
    }

    /// Lists all registered `(codec, backend)` decoder pairs.
    pub fn list_decoders(&self) -> Vec<(String, CodecBackendKind)> {
        self.decoders
            .read()
            .iter()
            .map(|(k, v)| (k.clone(), v.backend))
            .collect()
    }

    /// Lists all registered `(codec, backend)` encoder pairs.
    pub fn list_encoders(&self) -> Vec<(String, CodecBackendKind)> {
        self.encoders
            .read()
            .iter()
            .map(|(k, v)| (k.clone(), v.backend))
            .collect()
    }
}

fn normalize_codec_key(codec_name: &str) -> String {
    let lower = codec_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "hevc" | "hvc1" | "hev1" | "h.265" => "h265".to_string(),
        "avc" | "avc1" | "avc3" | "h.264" => "h264".to_string(),
        _ => lower,
    }
}

/// Pure-Rust audio decoder powered by `symphonia` (MP3, AAC, FLAC, WAV, OGG, MP4 audio).
pub struct SymphoniaAudioDecoder {
    bytes: Vec<u8>,
    extension_hint: Option<String>,
    sample_rate: u32,
    channels: u16,
    duration_us: i64,
}

impl SymphoniaAudioDecoder {
    /// Opens an audio or MP4 file from disk and validates that a supported audio track exists.
    pub fn open_path(path: &Path) -> MediaResult<Self> {
        let bytes = std::fs::read(path)?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        Self::from_bytes(bytes, ext.as_deref())
    }

    /// Opens an audio stream from in-memory bytes with an optional file extension hint.
    pub fn from_bytes(bytes: Vec<u8>, extension_hint: Option<&str>) -> MediaResult<Self> {
        let (sample_rate, channels, duration_us) = probe_audio_stream(&bytes, extension_hint)?;
        Ok(Self {
            bytes,
            extension_hint: extension_hint.map(|s| s.to_ascii_lowercase()),
            sample_rate,
            channels,
            duration_us,
        })
    }

    fn decode_internal(&self) -> MediaResult<AudioBuffer> {
        let cursor = Cursor::new(self.bytes.clone());
        let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = &self.extension_hint {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| MediaError::AudioDecode(format!("probe failed: {e}")))?;

        let mut format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
            .ok_or_else(|| MediaError::AudioDecode("no supported audio track found".into()))?;

        let track_id = track.id;
        let sample_rate = track.codec_params.sample_rate.unwrap_or(self.sample_rate);
        let channels = track
            .codec_params
            .channels
            .map(|c| c.count() as u16)
            .unwrap_or(self.channels);

        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| MediaError::AudioDecode(format!("decoder init failed: {e}")))?;

        let mut samples = Vec::new();
        loop {
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(SymphoniaError::ResetRequired) => {
                    decoder.reset();
                    continue;
                }
                Err(e) => return Err(MediaError::AudioDecode(format!("packet read failed: {e}"))),
            };

            if packet.track_id() != track_id {
                continue;
            }

            let decoded = match decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(MediaError::AudioDecode(format!("decode failed: {e}"))),
            };

            append_interleaved_f32(&decoded, &mut samples);
        }

        Ok(AudioBuffer::new(sample_rate, channels, 0, samples))
    }
}

impl AudioDecoder for SymphoniaAudioDecoder {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn duration_us(&self) -> i64 {
        self.duration_us
    }

    fn decode_all(&mut self) -> MediaResult<AudioBuffer> {
        self.decode_internal()
    }

    fn decode_range(&mut self, start_us: i64, end_us: i64) -> MediaResult<AudioBuffer> {
        if end_us <= start_us {
            return Ok(AudioBuffer::new(
                self.sample_rate,
                self.channels,
                start_us.max(0),
                Vec::new(),
            ));
        }
        let full = self.decode_internal()?;
        let sr = full.sample_rate as u128;
        let ch = full.channels as usize;
        if sr == 0 || ch == 0 {
            return Ok(full);
        }
        let start_frame = ((start_us.max(0) as u128 * sr) / 1_000_000) as usize;
        let end_frame = ((end_us.max(0) as u128 * sr) / 1_000_000) as usize;
        let total_frames = full.frame_count();
        let s = start_frame.min(total_frames);
        let e = end_frame.min(total_frames).max(s);
        let slice = full.samples[s * ch..e * ch].to_vec();
        Ok(AudioBuffer::new(
            full.sample_rate,
            full.channels,
            start_us.max(0),
            slice,
        ))
    }
}

fn probe_audio_stream(bytes: &[u8], extension_hint: Option<&str>) -> MediaResult<(u32, u16, i64)> {
    let cursor = Cursor::new(bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = extension_hint {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| MediaError::AudioDecode(format!("audio probe failed: {e}")))?;

    let track = probed
        .format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
        .ok_or_else(|| MediaError::AudioDecode("no supported audio track found".into()))?;

    let sample_rate = track.codec_params.sample_rate.unwrap_or(0);
    let channels = track
        .codec_params
        .channels
        .map(|c| c.count() as u16)
        .unwrap_or(1);

    let duration_us = match (track.codec_params.n_frames, track.codec_params.time_base) {
        (Some(n_frames), Some(tb)) => {
            let t = tb.calc_time(n_frames);
            (t.seconds as i64)
                .saturating_mul(1_000_000)
                .saturating_add((t.frac * 1_000_000.0).round() as i64)
        }
        (Some(n_frames), None) if sample_rate > 0 => {
            ((n_frames as i128 * 1_000_000) / sample_rate as i128) as i64
        }
        _ => 0,
    };

    Ok((sample_rate, channels, duration_us))
}

fn append_interleaved_f32(decoded: &AudioBufferRef<'_>, out: &mut Vec<f32>) {
    match decoded {
        AudioBufferRef::F32(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push(buf.chan(c)[f]);
                }
            }
        }
        AudioBufferRef::S16(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push(buf.chan(c)[f] as f32 / 32_768.0);
                }
            }
        }
        AudioBufferRef::S24(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push(buf.chan(c)[f].inner() as f32 / 8_388_608.0);
                }
            }
        }
        AudioBufferRef::S32(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push(buf.chan(c)[f] as f32 / 2_147_483_648.0);
                }
            }
        }
        AudioBufferRef::U8(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push((buf.chan(c)[f] as f32 - 128.0) / 128.0);
                }
            }
        }
        AudioBufferRef::F64(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push(buf.chan(c)[f] as f32);
                }
            }
        }
        AudioBufferRef::U16(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push((buf.chan(c)[f] as f32 - 32_768.0) / 32_768.0);
                }
            }
        }
        AudioBufferRef::U24(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push((buf.chan(c)[f].inner() as f32 - 8_388_608.0) / 8_388_608.0);
                }
            }
        }
        AudioBufferRef::U32(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push((buf.chan(c)[f] as f32 - 2_147_483_648.0) / 2_147_483_648.0);
                }
            }
        }
        AudioBufferRef::S8(buf) => {
            let ch = buf.spec().channels.count();
            let frames = buf.frames();
            out.reserve(frames * ch);
            for f in 0..frames {
                for c in 0..ch {
                    out.push(buf.chan(c)[f] as f32 / 128.0);
                }
            }
        }
    }
}

/// Probes a media file on disk using pure-Rust parsers (MP4/ISO-BMFF, WAV, or `symphonia` audio).
pub fn probe_media_file(path: &Path) -> MediaResult<MediaProbe> {
    let bytes = std::fs::read(path).map_err(|e| MediaError::ProbeFailed {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;

    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return probe_mp4_bytes(&bytes).map_err(|e| MediaError::ProbeFailed {
            path: path.to_path_buf(),
            reason: e.to_string(),
        });
    }

    if bytes.len() >= 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return probe_wav_bytes(&bytes).map_err(|e| MediaError::ProbeFailed {
            path: path.to_path_buf(),
            reason: e.to_string(),
        });
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let (sample_rate, channels, duration_us) =
        probe_audio_stream(&bytes, ext.as_deref()).map_err(|e| MediaError::ProbeFailed {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;
    let bitrate_bps = if duration_us > 0 {
        ((bytes.len() as u128 * 8 * 1_000_000) / duration_us as u128) as u64
    } else {
        (sample_rate as u64) * (channels as u64) * 16
    };
    Ok(MediaProbe {
        duration_us,
        width: 0,
        height: 0,
        fps_num: 0,
        fps_den: 1,
        has_audio: true,
        codec_name: ext.unwrap_or_else(|| "audio".to_string()),
        bitrate_bps,
    })
}

/// Probes a minimal RIFF/WAVE header without external decoders.
pub fn probe_wav_bytes(bytes: &[u8]) -> MediaResult<MediaProbe> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(MediaError::InvalidFormat("not a valid RIFF/WAVE buffer".into()));
    }

    let mut offset = 12usize;
    let mut sample_rate = 0u32;
    let mut byte_rate = 0u32;
    let mut data_size = 0u32;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]);
        let payload_start = offset + 8;
        let payload_end = payload_start.saturating_add(size as usize);
        if payload_end > bytes.len() {
            break;
        }
        if id == b"fmt " && size >= 16 {
            sample_rate = u32::from_le_bytes([
                bytes[payload_start + 4],
                bytes[payload_start + 5],
                bytes[payload_start + 6],
                bytes[payload_start + 7],
            ]);
            byte_rate = u32::from_le_bytes([
                bytes[payload_start + 8],
                bytes[payload_start + 9],
                bytes[payload_start + 10],
                bytes[payload_start + 11],
            ]);
        } else if id == b"data" {
            data_size = size;
        }
        offset = payload_end + (size as usize % 2);
    }

    if sample_rate == 0 || byte_rate == 0 {
        return Err(MediaError::InvalidFormat("WAV missing fmt chunk".into()));
    }

    let duration_us = ((data_size as u128 * 1_000_000) / byte_rate as u128) as i64;
    Ok(MediaProbe {
        duration_us,
        width: 0,
        height: 0,
        fps_num: 0,
        fps_den: 1,
        has_audio: true,
        codec_name: "pcm".to_string(),
        bitrate_bps: byte_rate as u64 * 8,
    })
}

/// Pure-Rust ISO-BMFF / MP4 box prober reading `ftyp`/`moov`/`mvhd`/`trak`/`tkhd`/`mdhd`/`hdlr`/`stsd`/`stsz`.
pub fn probe_mp4_bytes(bytes: &[u8]) -> MediaResult<MediaProbe> {
    if bytes.len() < 16 {
        return Err(MediaError::InvalidFormat("MP4 buffer too small".into()));
    }

    let mut found_ftyp = false;
    let mut found_moov = false;
    let mut probe = MediaProbe {
        duration_us: 0,
        width: 0,
        height: 0,
        fps_num: 0,
        fps_den: 1,
        has_audio: false,
        codec_name: "unknown".to_string(),
        bitrate_bps: 0,
    };
    let mut video_sample_count: u64 = 0;
    let mut video_duration_us: i64 = 0;

    for (box_type, payload) in iter_mp4_boxes(bytes) {
        match box_type {
            b"ftyp" => found_ftyp = true,
            b"moov" => {
                found_moov = true;
                for (child_type, child_payload) in iter_mp4_boxes(payload) {
                    match child_type {
                        b"mvhd" => {
                            if let Some((timescale, duration)) = parse_mvhd(child_payload) {
                                if timescale > 0 {
                                    probe.duration_us =
                                        ((duration as u128 * 1_000_000) / timescale as u128) as i64;
                                }
                            }
                        }
                        b"trak" => {
                            let info = parse_trak(child_payload);
                            if info.handler == *b"soun" {
                                probe.has_audio = true;
                                if probe.codec_name == "unknown" && !info.codec_name.is_empty() {
                                    probe.codec_name = info.codec_name;
                                }
                            } else if info.handler == *b"vide" {
                                probe.width = info.width;
                                probe.height = info.height;
                                if !info.codec_name.is_empty() {
                                    probe.codec_name = info.codec_name;
                                }
                                video_sample_count = info.sample_count;
                                video_duration_us = info.duration_us;
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    if !found_ftyp || !found_moov {
        return Err(MediaError::InvalidFormat(
            "MP4 missing required ftyp or moov box".into(),
        ));
    }

    let dur_for_fps = if video_duration_us > 0 {
        video_duration_us
    } else {
        probe.duration_us
    };
    if video_sample_count > 0 && dur_for_fps > 0 {
        let fps = (video_sample_count as f64 * 1_000_000.0 / dur_for_fps as f64).round();
        if (1.0..=240.0).contains(&fps) {
            probe.fps_num = fps as u32;
            probe.fps_den = 1;
        } else {
            probe.fps_num = video_sample_count.min(u32::MAX as u64) as u32;
            probe.fps_den = ((dur_for_fps as f64 / 1_000_000.0).round().max(1.0)) as u32;
        }
    }

    if probe.duration_us > 0 {
        probe.bitrate_bps = ((bytes.len() as u128 * 8 * 1_000_000) / probe.duration_us as u128) as u64;
    }

    Ok(probe)
}

struct TrakInfo {
    handler: [u8; 4],
    width: u32,
    height: u32,
    codec_name: String,
    sample_count: u64,
    duration_us: i64,
}

fn parse_trak(payload: &[u8]) -> TrakInfo {
    let mut info = TrakInfo {
        handler: [0; 4],
        width: 0,
        height: 0,
        codec_name: String::new(),
        sample_count: 0,
        duration_us: 0,
    };

    for (box_type, box_data) in iter_mp4_boxes(payload) {
        match box_type {
            b"tkhd" => {
                if let Some((w, h)) = parse_tkhd_dimensions(box_data) {
                    info.width = w;
                    info.height = h;
                }
            }
            b"mdia" => {
                for (mdia_type, mdia_data) in iter_mp4_boxes(box_data) {
                    match mdia_type {
                        b"hdlr" if mdia_data.len() >= 12 => {
                            info.handler.copy_from_slice(&mdia_data[8..12]);
                        }
                        b"mdhd" => {
                            if let Some((ts, dur)) = parse_mdhd(mdia_data) {
                                if ts > 0 {
                                    info.duration_us =
                                        ((dur as u128 * 1_000_000) / ts as u128) as i64;
                                }
                            }
                        }
                        b"minf" => {
                            for (minf_type, minf_data) in iter_mp4_boxes(mdia_data) {
                                if minf_type == b"stbl" {
                                    for (stbl_type, stbl_data) in iter_mp4_boxes(minf_data) {
                                        if stbl_type == b"stsd" {
                                            if let Some(codec) = parse_stsd_codec(stbl_data) {
                                                info.codec_name = codec;
                                            }
                                        } else if stbl_type == b"stsz" && stbl_data.len() >= 12 {
                                            info.sample_count = read_be_u32(stbl_data, 8) as u64;
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    info
}

fn parse_mvhd(data: &[u8]) -> Option<(u32, u64)> {
    if data.len() < 4 {
        return None;
    }
    let version = data[0];
    if version == 0 && data.len() >= 20 {
        let timescale = read_be_u32(data, 12);
        let duration = read_be_u32(data, 16) as u64;
        Some((timescale, duration))
    } else if version == 1 && data.len() >= 32 {
        let timescale = read_be_u32(data, 20);
        let duration = read_be_u64(data, 24);
        Some((timescale, duration))
    } else {
        None
    }
}

fn parse_mdhd(data: &[u8]) -> Option<(u32, u64)> {
    if data.len() < 4 {
        return None;
    }
    let version = data[0];
    if version == 0 && data.len() >= 20 {
        let timescale = read_be_u32(data, 12);
        let duration = read_be_u32(data, 16) as u64;
        Some((timescale, duration))
    } else if version == 1 && data.len() >= 32 {
        let timescale = read_be_u32(data, 20);
        let duration = read_be_u64(data, 24);
        Some((timescale, duration))
    } else {
        None
    }
}

fn parse_tkhd_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 4 {
        return None;
    }
    let version = data[0];
    let width_offset = if version == 0 { 76 } else { 88 };
    if data.len() < width_offset + 8 {
        return None;
    }
    // 16.16 fixed-point integers
    let width = read_be_u32(data, width_offset) >> 16;
    let height = read_be_u32(data, width_offset + 4) >> 16;
    Some((width, height))
}

fn parse_stsd_codec(data: &[u8]) -> Option<String> {
    if data.len() < 16 {
        return None;
    }
    let count = read_be_u32(data, 4);
    if count == 0 {
        return None;
    }
    let entry_fourcc = &data[12..16];
    let name = match entry_fourcc {
        b"avc1" | b"avc3" => "h264",
        b"hvc1" | b"hev1" => "h265",
        b"mp4a" => "aac",
        b"mp4v" => "mpeg4",
        b"av01" => "av1",
        b"vp09" => "vp9",
        b"raw " => "raw",
        other => {
            return Some(String::from_utf8_lossy(other).trim().to_ascii_lowercase());
        }
    };
    Some(name.to_string())
}

fn iter_mp4_boxes(mut data: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut boxes = Vec::new();
    while data.len() >= 8 {
        let size32 = read_be_u32(data, 0) as usize;
        let box_type = &data[4..8];
        let (header_len, box_size) = if size32 == 1 {
            if data.len() < 16 {
                break;
            }
            let size64 = read_be_u64(data, 8);
            let Ok(sz) = usize::try_from(size64) else {
                break;
            };
            (16usize, sz)
        } else if size32 == 0 {
            (8usize, data.len())
        } else {
            (8usize, size32)
        };

        if box_size < header_len || box_size > data.len() {
            break;
        }
        boxes.push((box_type, &data[header_len..box_size]));
        data = &data[box_size..];
    }
    boxes
}

fn read_be_u32(data: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn read_be_u64(data: &[u8], offset: usize) -> u64 {
    u64::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
        data[offset + 4],
        data[offset + 5],
        data[offset + 6],
        data[offset + 7],
    ])
}

/// Pure-Rust RIFF/WAVE 16-bit PCM writer.
pub struct WavWriter {
    file: File,
    sample_rate: u32,
    channels: u16,
    data_bytes: u32,
}

impl WavWriter {
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> MediaResult<Self> {
        if sample_rate == 0 || channels == 0 {
            return Err(MediaError::MuxError(
                "WAV sample_rate and channels must be > 0".into(),
            ));
        }
        let mut file = File::create(path)?;
        // Placeholder 44-byte header patched on finish()
        file.write_all(&[0u8; 44])?;
        Ok(Self {
            file,
            sample_rate,
            channels,
            data_bytes: 0,
        })
    }

    pub fn write_samples(&mut self, samples: &[f32]) -> MediaResult<()> {
        let mut buf = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            let clamped = s.clamp(-1.0, 1.0);
            let pcm = (clamped * 32_767.0).round() as i16;
            buf.extend_from_slice(&pcm.to_le_bytes());
        }
        self.file.write_all(&buf)?;
        self.data_bytes = self.data_bytes.saturating_add(buf.len() as u32);
        Ok(())
    }

    pub fn finish(mut self) -> MediaResult<()> {
        let byte_rate = self
            .sample_rate
            .saturating_mul(self.channels as u32)
            .saturating_mul(2);
        let block_align = self.channels.saturating_mul(2);
        let riff_size = 36u32.saturating_add(self.data_bytes);

        let mut header = [0u8; 44];
        header[0..4].copy_from_slice(b"RIFF");
        header[4..8].copy_from_slice(&riff_size.to_le_bytes());
        header[8..12].copy_from_slice(b"WAVE");
        header[12..16].copy_from_slice(b"fmt ");
        header[16..20].copy_from_slice(&16u32.to_le_bytes());
        header[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
        header[22..24].copy_from_slice(&self.channels.to_le_bytes());
        header[24..28].copy_from_slice(&self.sample_rate.to_le_bytes());
        header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
        header[32..34].copy_from_slice(&block_align.to_le_bytes());
        header[34..36].copy_from_slice(&16u16.to_le_bytes());
        header[36..40].copy_from_slice(b"data");
        header[40..44].copy_from_slice(&self.data_bytes.to_le_bytes());

        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.flush()?;
        Ok(())
    }
}

/// Pure-Rust minimal valid ISO-BMFF MP4 muxer for offline tests, proxy containers, and fallback export.
pub struct SimpleMp4Muxer {
    file: File,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    codec_fourcc: [u8; 4],
    mdat_start_offset: u64,
    sample_sizes: Vec<u32>,
    sample_offsets: Vec<u32>,
    has_audio: bool,
    audio_sample_rate: u32,
    audio_channels: u16,
}

impl SimpleMp4Muxer {
    pub fn create(
        path: &Path,
        width: u32,
        height: u32,
        fps_num: u32,
        fps_den: u32,
        codec_name: &str,
        has_audio: bool,
    ) -> MediaResult<Self> {
        if width == 0 || height == 0 || fps_num == 0 || fps_den == 0 {
            return Err(MediaError::MuxError(
                "width, height, fps_num, fps_den must be > 0".into(),
            ));
        }

        let codec_fourcc = match normalize_codec_key(codec_name).as_str() {
            "h265" => *b"hvc1",
            "h264" => *b"avc1",
            _ => *b"avc1",
        };

        let mut file = File::create(path)?;
        // ftyp box (28 bytes)
        let mut ftyp = Vec::with_capacity(28);
        ftyp.extend_from_slice(&28u32.to_be_bytes());
        ftyp.extend_from_slice(b"ftyp");
        ftyp.extend_from_slice(b"isom");
        ftyp.extend_from_slice(&0x0000_0200u32.to_be_bytes());
        ftyp.extend_from_slice(b"isom");
        ftyp.extend_from_slice(b"iso2");
        ftyp.extend_from_slice(b"mp41");
        file.write_all(&ftyp)?;

        // mdat box header (8 bytes, patched on finish)
        let mdat_start_offset = 28u64;
        file.write_all(&8u32.to_be_bytes())?;
        file.write_all(b"mdat")?;

        Ok(Self {
            file,
            width,
            height,
            fps_num,
            fps_den,
            codec_fourcc,
            mdat_start_offset,
            sample_sizes: Vec::new(),
            sample_offsets: Vec::new(),
            has_audio,
            audio_sample_rate: 48_000,
            audio_channels: 2,
        })
    }

    /// Appends one encoded/sample video frame payload into `mdat`.
    pub fn write_video_sample(&mut self, payload: &[u8]) -> MediaResult<()> {
        let offset = self.file.stream_position()?;
        let offset32 = u32::try_from(offset)
            .map_err(|_| MediaError::MuxError("MP4 file exceeded 4 GiB offset limit".into()))?;
        let size32 = u32::try_from(payload.len())
            .map_err(|_| MediaError::MuxError("frame payload exceeded u32 size".into()))?;

        self.file.write_all(payload)?;
        self.sample_offsets.push(offset32);
        self.sample_sizes.push(size32);
        Ok(())
    }

    /// Appends interleaved float32 audio metadata/payload into the container.
    pub fn write_audio_buffer(&mut self, audio: &AudioBuffer) -> MediaResult<()> {
        self.has_audio = true;
        self.audio_sample_rate = audio.sample_rate.max(1);
        self.audio_channels = audio.channels.max(1);
        let mut bytes = Vec::with_capacity(audio.samples.len() * 2);
        for &s in &audio.samples {
            let pcm = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }
        self.file.write_all(&bytes)?;
        Ok(())
    }

    /// Finalizes `mdat` size and appends a valid `moov` box.
    pub fn finish(mut self) -> MediaResult<()> {
        let mdat_end = self.file.stream_position()?;
        let mdat_size = mdat_end.saturating_sub(self.mdat_start_offset);
        let mdat_size32 = u32::try_from(mdat_size)
            .map_err(|_| MediaError::MuxError("mdat exceeded 4 GiB".into()))?;

        self.file.seek(SeekFrom::Start(self.mdat_start_offset))?;
        self.file.write_all(&mdat_size32.to_be_bytes())?;
        self.file.seek(SeekFrom::Start(mdat_end))?;

        let moov = self.build_moov();
        self.file.write_all(&moov)?;
        self.file.flush()?;
        Ok(())
    }

    fn build_moov(&self) -> Vec<u8> {
        // Use timescale = fps_num * 1000 so per-sample delta is exact integer (fps_den * 1000)
        let timescale = self.fps_num.saturating_mul(1000).max(1000);
        let sample_delta = self.fps_den.saturating_mul(1000).max(1);
        let sample_count = self.sample_sizes.len() as u32;
        let duration = sample_count.saturating_mul(sample_delta);

        let mvhd = build_mvhd(timescale, duration, if self.has_audio { 3 } else { 2 });
        let vide_trak = build_video_trak(
            1,
            self.width,
            self.height,
            timescale,
            duration,
            sample_delta,
            &self.codec_fourcc,
            &self.sample_sizes,
            &self.sample_offsets,
        );

        let mut children = Vec::new();
        children.extend_from_slice(&mvhd);
        children.extend_from_slice(&vide_trak);
        if self.has_audio {
            let audio_trak =
                build_audio_trak(2, self.audio_sample_rate, self.audio_channels, duration, timescale);
            children.extend_from_slice(&audio_trak);
        }
        make_box(b"moov", &children)
    }
}

fn make_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let total = (8 + payload.len()) as u32;
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(payload);
    out
}

fn make_full_box(fourcc: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.push(version);
    body.push(((flags >> 16) & 0xff) as u8);
    body.push(((flags >> 8) & 0xff) as u8);
    body.push((flags & 0xff) as u8);
    body.extend_from_slice(payload);
    make_box(fourcc, &body)
}

fn build_mvhd(timescale: u32, duration: u32, next_track_id: u32) -> Vec<u8> {
    let mut p = Vec::with_capacity(96);
    p.extend_from_slice(&0u32.to_be_bytes()); // creation_time
    p.extend_from_slice(&0u32.to_be_bytes()); // modification_time
    p.extend_from_slice(&timescale.to_be_bytes());
    p.extend_from_slice(&duration.to_be_bytes());
    p.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
    p.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
    p.extend_from_slice(&[0u8; 10]); // reserved
    // Unity matrix (9 * i32)
    for v in [
        0x0001_0000u32,
        0,
        0,
        0,
        0x0001_0000,
        0,
        0,
        0,
        0x4000_0000,
    ] {
        p.extend_from_slice(&v.to_be_bytes());
    }
    p.extend_from_slice(&[0u8; 24]); // pre_defined
    p.extend_from_slice(&next_track_id.to_be_bytes());
    make_full_box(b"mvhd", 0, 0, &p)
}

#[allow(clippy::too_many_arguments)]
fn build_video_trak(
    track_id: u32,
    width: u32,
    height: u32,
    timescale: u32,
    duration: u32,
    sample_delta: u32,
    codec_fourcc: &[u8; 4],
    sample_sizes: &[u32],
    sample_offsets: &[u32],
) -> Vec<u8> {
    let tkhd = build_tkhd(track_id, duration, width, height);
    let mdhd = build_mdhd(timescale, duration);
    let hdlr = build_hdlr(b"vide", b"VideoHandler\0");
    let vmhd = make_full_box(b"vmhd", 0, 1, &[0u8; 8]);
    let dinf = build_dinf();
    let stsd = build_video_stsd(codec_fourcc, width, height);
    let stts = build_stts(sample_sizes.len() as u32, sample_delta);
    let stsc = build_stsc();
    let stsz = build_stsz(sample_sizes);
    let stco = build_stco(sample_offsets);

    let mut stbl_body = Vec::new();
    stbl_body.extend_from_slice(&stsd);
    stbl_body.extend_from_slice(&stts);
    stbl_body.extend_from_slice(&stsc);
    stbl_body.extend_from_slice(&stsz);
    stbl_body.extend_from_slice(&stco);
    let stbl = make_box(b"stbl", &stbl_body);

    let mut minf_body = Vec::new();
    minf_body.extend_from_slice(&vmhd);
    minf_body.extend_from_slice(&dinf);
    minf_body.extend_from_slice(&stbl);
    let minf = make_box(b"minf", &minf_body);

    let mut mdia_body = Vec::new();
    mdia_body.extend_from_slice(&mdhd);
    mdia_body.extend_from_slice(&hdlr);
    mdia_body.extend_from_slice(&minf);
    let mdia = make_box(b"mdia", &mdia_body);

    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd);
    trak_body.extend_from_slice(&mdia);
    make_box(b"trak", &trak_body)
}

fn build_audio_trak(
    track_id: u32,
    sample_rate: u32,
    channels: u16,
    duration: u32,
    timescale: u32,
) -> Vec<u8> {
    let tkhd = build_tkhd(track_id, duration, 0, 0);
    let mdhd = build_mdhd(timescale, duration);
    let hdlr = build_hdlr(b"soun", b"SoundHandler\0");
    let smhd = make_full_box(b"smhd", 0, 0, &[0u8; 4]);
    let dinf = build_dinf();

    // Minimal mp4a sample entry
    let mut mp4a = Vec::new();
    mp4a.extend_from_slice(&[0u8; 6]); // reserved
    mp4a.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
    mp4a.extend_from_slice(&[0u8; 8]); // reserved
    mp4a.extend_from_slice(&channels.to_be_bytes()); // channelcount
    mp4a.extend_from_slice(&16u16.to_be_bytes()); // samplesize
    mp4a.extend_from_slice(&[0u8; 4]); // pre_defined + reserved
    mp4a.extend_from_slice(&(sample_rate << 16).to_be_bytes());
    let mp4a_box = make_box(b"mp4a", &mp4a);
    let mut stsd_body = Vec::new();
    stsd_body.extend_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&mp4a_box);
    let stsd = make_full_box(b"stsd", 0, 0, &stsd_body);

    let stts = build_stts(0, 1);
    let stsc = build_stsc();
    let stsz = build_stsz(&[]);
    let stco = build_stco(&[]);

    let mut stbl_body = Vec::new();
    stbl_body.extend_from_slice(&stsd);
    stbl_body.extend_from_slice(&stts);
    stbl_body.extend_from_slice(&stsc);
    stbl_body.extend_from_slice(&stsz);
    stbl_body.extend_from_slice(&stco);
    let stbl = make_box(b"stbl", &stbl_body);

    let mut minf_body = Vec::new();
    minf_body.extend_from_slice(&smhd);
    minf_body.extend_from_slice(&dinf);
    minf_body.extend_from_slice(&stbl);
    let minf = make_box(b"minf", &minf_body);

    let mut mdia_body = Vec::new();
    mdia_body.extend_from_slice(&mdhd);
    mdia_body.extend_from_slice(&hdlr);
    mdia_body.extend_from_slice(&minf);
    let mdia = make_box(b"mdia", &mdia_body);

    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd);
    trak_body.extend_from_slice(&mdia);
    make_box(b"trak", &trak_body)
}

fn build_tkhd(track_id: u32, duration: u32, width: u32, height: u32) -> Vec<u8> {
    let mut p = Vec::with_capacity(80);
    p.extend_from_slice(&0u32.to_be_bytes()); // creation
    p.extend_from_slice(&0u32.to_be_bytes()); // modification
    p.extend_from_slice(&track_id.to_be_bytes());
    p.extend_from_slice(&0u32.to_be_bytes()); // reserved
    p.extend_from_slice(&duration.to_be_bytes());
    p.extend_from_slice(&[0u8; 8]); // reserved
    p.extend_from_slice(&0u16.to_be_bytes()); // layer
    p.extend_from_slice(&0u16.to_be_bytes()); // alternate_group
    p.extend_from_slice(&0u16.to_be_bytes()); // volume
    p.extend_from_slice(&0u16.to_be_bytes()); // reserved
    for v in [
        0x0001_0000u32,
        0,
        0,
        0,
        0x0001_0000,
        0,
        0,
        0,
        0x4000_0000,
    ] {
        p.extend_from_slice(&v.to_be_bytes());
    }
    p.extend_from_slice(&(width << 16).to_be_bytes());
    p.extend_from_slice(&(height << 16).to_be_bytes());
    make_full_box(b"tkhd", 0, 0x0003, &p)
}

fn build_mdhd(timescale: u32, duration: u32) -> Vec<u8> {
    let mut p = Vec::with_capacity(20);
    p.extend_from_slice(&0u32.to_be_bytes());
    p.extend_from_slice(&0u32.to_be_bytes());
    p.extend_from_slice(&timescale.to_be_bytes());
    p.extend_from_slice(&duration.to_be_bytes());
    p.extend_from_slice(&0x55c4u16.to_be_bytes()); // lang 'und'
    p.extend_from_slice(&0u16.to_be_bytes());
    make_full_box(b"mdhd", 0, 0, &p)
}

fn build_hdlr(handler_type: &[u8; 4], name: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(20 + name.len());
    p.extend_from_slice(&0u32.to_be_bytes()); // pre_defined
    p.extend_from_slice(handler_type);
    p.extend_from_slice(&[0u8; 12]); // reserved
    p.extend_from_slice(name);
    make_full_box(b"hdlr", 0, 0, &p)
}

fn build_dinf() -> Vec<u8> {
    let url = make_full_box(b"url ", 0, 1, &[]);
    let mut dref_body = Vec::new();
    dref_body.extend_from_slice(&1u32.to_be_bytes());
    dref_body.extend_from_slice(&url);
    let dref = make_full_box(b"dref", 0, 0, &dref_body);
    make_box(b"dinf", &dref)
}

fn build_video_stsd(codec_fourcc: &[u8; 4], width: u32, height: u32) -> Vec<u8> {
    let mut entry = Vec::with_capacity(78);
    entry.extend_from_slice(&[0u8; 6]); // reserved
    entry.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
    entry.extend_from_slice(&[0u8; 16]); // pre_defined + reserved
    entry.extend_from_slice(&(width as u16).to_be_bytes());
    entry.extend_from_slice(&(height as u16).to_be_bytes());
    entry.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // horiz res 72 dpi
    entry.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // vert res 72 dpi
    entry.extend_from_slice(&0u32.to_be_bytes()); // reserved
    entry.extend_from_slice(&1u16.to_be_bytes()); // frame_count
    entry.extend_from_slice(&[0u8; 32]); // compressorname
    entry.extend_from_slice(&0x0018u16.to_be_bytes()); // depth 24
    entry.extend_from_slice(&0xffffu16.to_be_bytes()); // pre_defined -1
    let sample_entry = make_box(codec_fourcc, &entry);

    let mut stsd_body = Vec::with_capacity(4 + sample_entry.len());
    stsd_body.extend_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&sample_entry);
    make_full_box(b"stsd", 0, 0, &stsd_body)
}

fn build_stts(sample_count: u32, sample_delta: u32) -> Vec<u8> {
    let mut body = Vec::new();
    if sample_count == 0 {
        body.extend_from_slice(&0u32.to_be_bytes());
    } else {
        body.extend_from_slice(&1u32.to_be_bytes());
        body.extend_from_slice(&sample_count.to_be_bytes());
        body.extend_from_slice(&sample_delta.to_be_bytes());
    }
    make_full_box(b"stts", 0, 0, &body)
}

fn build_stsc() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend_from_slice(&1u32.to_be_bytes()); // first_chunk
    body.extend_from_slice(&1u32.to_be_bytes()); // samples_per_chunk
    body.extend_from_slice(&1u32.to_be_bytes()); // sample_description_index
    make_full_box(b"stsc", 0, 0, &body)
}

fn build_stsz(sample_sizes: &[u32]) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + sample_sizes.len() * 4);
    body.extend_from_slice(&0u32.to_be_bytes()); // variable sizes
    body.extend_from_slice(&(sample_sizes.len() as u32).to_be_bytes());
    for &s in sample_sizes {
        body.extend_from_slice(&s.to_be_bytes());
    }
    make_full_box(b"stsz", 0, 0, &body)
}

fn build_stco(chunk_offsets: &[u32]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + chunk_offsets.len() * 4);
    body.extend_from_slice(&(chunk_offsets.len() as u32).to_be_bytes());
    for &o in chunk_offsets {
        body.extend_from_slice(&o.to_be_bytes());
    }
    make_full_box(b"stco", 0, 0, &body)
}

/// Converts IEEE-754 binary16 bits to `f32`.
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) as u32) << 31;
    let exp = ((bits >> 10) & 0x1f) as i32;
    let mant = (bits & 0x03ff) as u32;

    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        // Subnormal
        let mut m = mant;
        let mut e = -14i32;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03ff;
        let exp32 = ((e + 127) as u32) << 23;
        return f32::from_bits(sign | exp32 | (m << 13));
    }
    if exp == 31 {
        return f32::from_bits(sign | 0x7f80_0000 | (mant << 13));
    }
    let exp32 = ((exp - 15 + 127) as u32) << 23;
    f32::from_bits(sign | exp32 | (mant << 13))
}

/// Converts an `f32` value to IEEE-754 binary16 bits.
pub fn f32_to_f16(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 31) & 0x1) as u16;
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mant = (bits & 0x007f_ffff) >> 13;

    if exp <= 0 {
        return sign << 15;
    }
    if exp >= 31 {
        return (sign << 15) | 0x7c00;
    }
    (sign << 15) | ((exp as u16) << 10) | (mant as u16)
}

fn linear_to_srgb_u8(val: f32) -> u8 {
    let c = val.clamp(0.0, 1.0);
    let srgb = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (srgb.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Optional FFmpeg CLI fallback adapter enabled via `--features ffmpeg-fallback`.
#[cfg(feature = "ffmpeg-fallback")]
pub mod ffmpeg_fallback {
    use std::path::Path;
    use std::process::Command;

    use crate::codec::{MediaProbe, VideoFrame};
    use crate::error::{MediaError, MediaResult};

    /// Adapter invoking `ffprobe` / `ffmpeg` using safe argument arrays (never shell strings).
    pub struct FfmpegAdapter {
        ffmpeg_bin: String,
        ffprobe_bin: String,
    }

    impl Default for FfmpegAdapter {
        fn default() -> Self {
            Self {
                ffmpeg_bin: "ffmpeg".to_string(),
                ffprobe_bin: "ffprobe".to_string(),
            }
        }
    }

    impl FfmpegAdapter {
        pub fn new(ffmpeg_bin: impl Into<String>, ffprobe_bin: impl Into<String>) -> Self {
            Self {
                ffmpeg_bin: ffmpeg_bin.into(),
                ffprobe_bin: ffprobe_bin.into(),
            }
        }

        pub fn probe(&self, path: &Path) -> MediaResult<MediaProbe> {
            let output = Command::new(&self.ffprobe_bin)
                .args([
                    "-v",
                    "error",
                    "-print_format",
                    "json",
                    "-show_format",
                    "-show_streams",
                ])
                .arg(path)
                .output()
                .map_err(|e| MediaError::ExternalTool(format!("ffprobe exec failed: {e}")))?;

            if !output.status.success() {
                return Err(MediaError::ExternalTool(
                    String::from_utf8_lossy(&output.stderr).trim().to_string(),
                ));
            }

            let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
            let streams = json["streams"].as_array().cloned().unwrap_or_default();
            let video = streams.iter().find(|s| s["codec_type"] == "video");
            let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");

            let width = video
                .and_then(|v| v["width"].as_u64())
                .unwrap_or(0) as u32;
            let height = video
                .and_then(|v| v["height"].as_u64())
                .unwrap_or(0) as u32;
            let codec_name = video
                .and_then(|v| v["codec_name"].as_str())
                .unwrap_or("unknown")
                .to_string();

            let (fps_num, fps_den) = video
                .and_then(|v| v["r_frame_rate"].as_str())
                .and_then(|r| {
                    let (n, d) = r.split_once('/')?;
                    Some((n.parse::<u32>().ok()?, d.parse::<u32>().ok()?))
                })
                .unwrap_or((30, 1));

            let duration_secs = json["format"]["duration"]
                .as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            let bitrate_bps = json["format"]["bit_rate"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);

            Ok(MediaProbe {
                duration_us: (duration_secs * 1_000_000.0).round() as i64,
                width,
                height,
                fps_num,
                fps_den: fps_den.max(1),
                has_audio,
                codec_name,
                bitrate_bps,
            })
        }

        pub fn decode_single_frame(
            &self,
            path: &Path,
            pts_us: i64,
            width: u32,
            height: u32,
        ) -> MediaResult<VideoFrame> {
            let ss = format!("{:.6}", (pts_us.max(0) as f64) / 1_000_000.0);
            let size = format!("{width}x{height}");
            let output = Command::new(&self.ffmpeg_bin)
                .args(["-v", "error", "-ss", &ss, "-i"])
                .arg(path)
                .args([
                    "-frames:v",
                    "1",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-s",
                    &size,
                    "pipe:1",
                ])
                .output()
                .map_err(|e| MediaError::ExternalTool(format!("ffmpeg exec failed: {e}")))?;

            if !output.status.success() {
                return Err(MediaError::ExternalTool(
                    String::from_utf8_lossy(&output.stderr).trim().to_string(),
                ));
            }
            VideoFrame::new_rgba8(width, height, pts_us, output.stdout)
        }
    }
}

//! Surface lifecycle recovery, Hold-Last-Valid-Frame state controller, and
//! 256-byte-aligned strided RGBA packing for `wgpu` uploads.

use crate::params::RgbaImageF32;

/// Categorized `wgpu::SurfaceError` conditions handled without dropping preview output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceErrorKind {
    Lost,
    Outdated,
    Timeout,
    OutOfMemory,
    Other(String),
}

/// Recovery instruction returned by [`FrameHoldController::handle_surface_error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceRecoveryAction {
    ReconfigureAndRetry { width: u32, height: u32 },
    SkipFrameKeepLastValid,
    EvictCachesAndRetry,
    LogAndHoldLastValid,
}

/// Tracks the last valid decoded/rendered frame across seeks, mode switches, and app
/// background/resume transitions so the preview never flashes black.
#[derive(Debug, Clone, Default)]
pub struct FrameHoldController {
    pub last_valid_frame: Option<RgbaImageF32>,
    pub surface_width: u32,
    pub surface_height: u32,
    pub paused: bool,
    pub needs_redraw: bool,
}

impl FrameHoldController {
    /// Create a controller with optional initial surface dimensions.
    ///
    /// If either dimension is `0`, dimensions remain `0x0` until a valid size is provided.
    pub fn new(width: u32, height: u32) -> Self {
        let mut ctrl = Self::default();
        ctrl.configure_surface(width, height);
        ctrl
    }

    /// Update surface dimensions, ignoring `0x0` (or single-zero) dimensions so `wgpu`
    /// never panics or destroys the last valid surface configuration.
    pub fn configure_surface(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            eprintln!(
                "[WGPU] ignoring degenerate surface size {width}x{height} (keeping {}x{})",
                self.surface_width, self.surface_height
            );
            return false;
        }
        self.surface_width = width;
        self.surface_height = height;
        self.needs_redraw = true;
        true
    }

    /// Pause rendering on app background/resign-active while preserving `last_valid_frame`.
    pub fn on_background(&mut self) {
        self.paused = true;
        eprintln!(
            "[WGPU] surface entering background (holding last valid frame: {})",
            self.last_valid_frame.is_some()
        );
    }

    /// Resume rendering after foreground return, rebinding valid dimensions and flagging redraw.
    pub fn on_resume(&mut self, width: u32, height: u32) -> bool {
        self.paused = false;
        if width > 0 && height > 0 {
            self.surface_width = width;
            self.surface_height = height;
        } else {
            eprintln!(
                "[WGPU] resume received {width}x{height}; retaining {}x{}",
                self.surface_width, self.surface_height
            );
        }
        self.needs_redraw = true;
        self.surface_width > 0 && self.surface_height > 0
    }

    /// Accept a newly rendered frame if non-empty, or hold and return the last valid frame.
    pub fn resolve_frame(&mut self, decoded: Option<RgbaImageF32>) -> Option<&RgbaImageF32> {
        if let Some(frame) = decoded {
            if frame.width > 0 && frame.height > 0 && !frame.pixels.is_empty() {
                self.last_valid_frame = Some(frame);
                self.needs_redraw = false;
            } else {
                eprintln!(
                    "[WGPU] ignoring empty decoded frame {}x{}; holding last valid",
                    frame.width, frame.height
                );
            }
        }
        self.last_valid_frame.as_ref()
    }

    /// Map a `wgpu` surface error to a safe recovery action while logging `[WGPU]`.
    pub fn handle_surface_error(&mut self, err: SurfaceErrorKind) -> SurfaceRecoveryAction {
        match err {
            SurfaceErrorKind::Lost | SurfaceErrorKind::Outdated => {
                if self.surface_width > 0 && self.surface_height > 0 {
                    self.needs_redraw = true;
                    eprintln!(
                        "[WGPU] surface {:?}; reconfiguring to {}x{}",
                        err, self.surface_width, self.surface_height
                    );
                    SurfaceRecoveryAction::ReconfigureAndRetry {
                        width: self.surface_width,
                        height: self.surface_height,
                    }
                } else {
                    eprintln!(
                        "[WGPU] surface {:?} with unconfigured dimensions; holding last valid",
                        err
                    );
                    SurfaceRecoveryAction::LogAndHoldLastValid
                }
            }
            SurfaceErrorKind::Timeout => {
                eprintln!("[WGPU] surface acquire timeout; skipping frame and holding last valid");
                SurfaceRecoveryAction::SkipFrameKeepLastValid
            }
            SurfaceErrorKind::OutOfMemory => {
                eprintln!("[WGPU] surface out of memory; evicting caches and retrying");
                SurfaceRecoveryAction::EvictCachesAndRetry
            }
            SurfaceErrorKind::Other(msg) => {
                eprintln!("[WGPU] unexpected surface error ({msg}); holding last valid");
                SurfaceRecoveryAction::LogAndHoldLastValid
            }
        }
    }

    /// Explicitly drop the cached frame (e.g. when closing a project).
    pub fn clear_last_frame(&mut self) {
        self.last_valid_frame = None;
    }
}

/// Repack an RGBA8 buffer with arbitrary `src_stride` into a tightly aligned buffer whose
/// `bytes_per_row` is a multiple of `wgpu::COPY_BYTES_PER_ROW_ALIGNMENT` (256 bytes).
///
/// Returns `None` if dimensions are zero, `src_stride < width * 4`, or input bytes are too short.
pub fn pack_strided_rgba_for_wgpu(
    rgba: &[u8],
    width: u32,
    height: u32,
    src_stride: usize,
) -> Option<(Vec<u8>, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(4)?;
    if src_stride < row_bytes {
        return None;
    }
    let required = (height as usize - 1)
        .checked_mul(src_stride)?
        .checked_add(row_bytes)?;
    if rgba.len() < required {
        return None;
    }

    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let row_bytes_u32 = u32::try_from(row_bytes).ok()?;
    let bytes_per_row = row_bytes_u32.div_ceil(align).checked_mul(align)?;
    let dst_stride = bytes_per_row as usize;
    let total_dst = dst_stride.checked_mul(height as usize)?;

    let mut packed = vec![0u8; total_dst];
    for y in 0..(height as usize) {
        let src_start = y * src_stride;
        let dst_start = y * dst_stride;
        packed[dst_start..dst_start + row_bytes]
            .copy_from_slice(&rgba[src_start..src_start + row_bytes]);
    }

    Some((packed, bytes_per_row))
}

//! Hardware decoder lifecycle guards: LRU pool cap, seek coalescing, and bounded error recovery.

use std::collections::HashSet;

use parking_lot::Mutex;

/// Default cap on simultaneously active hardware video decoders on mobile devices.
pub const DEFAULT_MAX_HW_DECODERS: usize = 3;

/// Default maximum consecutive decode/EOF recovery retries before failing open.
pub const DEFAULT_MAX_DECODE_RETRIES: u32 = 3;

/// Thread-safe LRU pool capping active hardware decoders (e.g. Android `MediaCodec` / iOS `VideoToolbox`).
pub struct DecoderPool {
    max_decoders: usize,
    /// Ordered from least-recently-used (front) to most-recently-used (back).
    active: Mutex<Vec<String>>,
}

impl Default for DecoderPool {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HW_DECODERS)
    }
}

impl DecoderPool {
    /// Creates a new decoder pool with a minimum capacity of `1`.
    pub fn new(max_decoders: usize) -> Self {
        Self {
            max_decoders: max_decoders.max(1),
            active: Mutex::new(Vec::new()),
        }
    }

    /// Configured maximum number of active decoders.
    pub fn max_decoders(&self) -> usize {
        self.max_decoders
    }

    /// Current number of active clip decoders.
    pub fn active_count(&self) -> usize {
        self.active.lock().len()
    }

    /// Snapshot of currently tracked clip IDs in LRU -> MRU order.
    pub fn active_ids(&self) -> Vec<String> {
        self.active.lock().clone()
    }

    /// Marks `clip_id` as opened/most-recently-used and returns any LRU-evicted clip IDs.
    pub fn open_or_touch(&self, clip_id: &str) -> Vec<String> {
        let mut active = self.active.lock();
        if let Some(pos) = active.iter().position(|id| id == clip_id) {
            let id = active.remove(pos);
            active.push(id);
            return Vec::new();
        }

        active.push(clip_id.to_string());
        let mut evicted = Vec::new();
        while active.len() > self.max_decoders {
            let lru_id = active.remove(0);
            eprintln!(
                "[DECODER] Evicting LRU decoder for clip '{lru_id}' (cap={})",
                self.max_decoders
            );
            evicted.push(lru_id);
        }
        eprintln!(
            "[DECODER] Opened decoder for clip '{clip_id}' (active={}/{})",
            active.len(),
            self.max_decoders
        );
        evicted
    }

    /// Releases the decoder associated with `clip_id`, returning `true` if it was active.
    pub fn release_clip(&self, clip_id: &str) -> bool {
        let mut active = self.active.lock();
        if let Some(pos) = active.iter().position(|id| id == clip_id) {
            active.remove(pos);
            eprintln!(
                "[DECODER] Released decoder for clip '{clip_id}' (active={}/{})",
                active.len(),
                self.max_decoders
            );
            true
        } else {
            false
        }
    }

    /// Releases every active decoder whose clip ID is not listed in `active_ids`.
    pub fn release_inactive(&self, active_ids: &[&str]) -> Vec<String> {
        let keep: HashSet<&str> = active_ids.iter().copied().collect();
        let mut active = self.active.lock();
        let mut released = Vec::new();
        let mut retained = Vec::with_capacity(active.len());

        for id in active.drain(..) {
            if keep.contains(id.as_str()) {
                retained.push(id);
            } else {
                eprintln!("[DECODER] Releasing inactive decoder for clip '{id}'");
                released.push(id);
            }
        }
        *active = retained;
        released
    }
}

/// Coalesces rapid scrub/seek bursts so decoders only process the latest clamped timestamp.
#[derive(Default)]
pub struct SeekCoalescer {
    pending_us: Mutex<Option<i64>>,
}

impl SeekCoalescer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clamps `target_us` to `[0, duration_us]` (returns `0` when `duration_us <= 0`)
    /// and stores it as the latest pending seek, overwriting any older unconsumed target.
    pub fn request_seek(&self, target_us: i64, duration_us: i64) -> i64 {
        let clamped = clamp_media_pts(target_us, duration_us);
        *self.pending_us.lock() = Some(clamped);
        clamped
    }

    /// Returns and clears the latest coalesced seek target, if any.
    pub fn take_latest(&self) -> Option<i64> {
        self.pending_us.lock().take()
    }

    /// Returns `true` when an unconsumed seek target is queued.
    pub fn has_pending(&self) -> bool {
        self.pending_us.lock().is_some()
    }
}

/// Tracks consecutive decode/EOF failures and issues bounded keyframe-aligned retry targets.
pub struct DecodeRecoveryState {
    max_retries: u32,
    consecutive_errors: u32,
}

impl Default for DecodeRecoveryState {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_DECODE_RETRIES)
    }
}

impl DecodeRecoveryState {
    pub fn new(max_retries: u32) -> Self {
        Self {
            max_retries,
            consecutive_errors: 0,
        }
    }

    pub fn max_retries(&self) -> u32 {
        self.max_retries
    }

    pub fn consecutive_errors(&self) -> u32 {
        self.consecutive_errors
    }

    pub fn is_exhausted(&self) -> bool {
        self.consecutive_errors > self.max_retries
    }

    /// Clears consecutive error state after a valid decoded frame.
    pub fn record_success(&mut self) {
        if self.consecutive_errors > 0 {
            eprintln!(
                "[DECODER] Decode recovered after {} consecutive error(s)",
                self.consecutive_errors
            );
            self.consecutive_errors = 0;
        }
    }

    /// Records a decode/EOF error and returns a clamped keyframe timestamp to retry from,
    /// or `None` once `max_retries` has been exceeded.
    pub fn record_error(&mut self, nearest_keyframe_us: i64, duration_us: i64) -> Option<i64> {
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        if self.consecutive_errors <= self.max_retries {
            let retry_pts = clamp_media_pts(nearest_keyframe_us, duration_us);
            eprintln!(
                "[DECODER] Decode error #{}/{}; scheduling reset+retry from {retry_pts} us",
                self.consecutive_errors, self.max_retries
            );
            Some(retry_pts)
        } else {
            eprintln!(
                "[DECODER] Decode error #{}; retries exhausted (max={})",
                self.consecutive_errors, self.max_retries
            );
            None
        }
    }

    /// Manually resets retry counters (e.g. when user replaces a clip).
    pub fn reset(&mut self) {
        self.consecutive_errors = 0;
    }
}

fn clamp_media_pts(pts_us: i64, duration_us: i64) -> i64 {
    if duration_us <= 0 {
        0
    } else {
        pts_us.clamp(0, duration_us)
    }
}

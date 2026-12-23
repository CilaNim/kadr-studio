use std::num::NonZeroUsize;
use std::sync::Arc;

use lru::LruCache;
use parking_lot::Mutex;
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::{Deserialize, Serialize};

use crate::codec::{VideoDecoder, VideoFrame};
use crate::error::MediaResult;

/// Memory pressure signal mapped from Android `onTrimMemory` / iOS `didReceiveMemoryWarning`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryPressure {
    Normal,
    /// Evicts approximately 50% of cached bytes (and entries).
    Moderate,
    /// Clears 100% of cached frames and thumbnails immediately.
    Critical,
}

/// Resolution/pipeline tier distinguishing cached preview, proxy, and export frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CacheTier {
    Preview,
    Proxy,
    Export,
}

/// Cache lookup key for decoded video frames.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FrameKey {
    pub media_id: String,
    pub pts_us: i64,
    pub tier: CacheTier,
}

impl FrameKey {
    pub fn new(media_id: impl Into<String>, pts_us: i64, tier: CacheTier) -> Self {
        Self {
            media_id: media_id.into(),
            pts_us,
            tier,
        }
    }
}

/// Cache lookup key for downscaled filmstrip thumbnails.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ThumbnailKey {
    pub media_id: String,
    pub pts_us: i64,
    pub width: u32,
    pub height: u32,
}

impl ThumbnailKey {
    pub fn new(media_id: impl Into<String>, pts_us: i64, width: u32, height: u32) -> Self {
        Self {
            media_id: media_id.into(),
            pts_us,
            width,
            height,
        }
    }
}

/// Runtime telemetry snapshot for byte-budgeted LRU caches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    pub entries: usize,
    pub used_bytes: usize,
    pub max_bytes: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

struct ByteLruState<K> {
    lru: LruCache<K, Arc<VideoFrame>>,
    used_bytes: usize,
    max_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl<K: Eq + std::hash::Hash> ByteLruState<K> {
    fn new(max_bytes: usize) -> Self {
        // Capacity is bounded by byte budget; use unbounded LRU slots with explicit byte eviction.
        let cap = NonZeroUsize::new(usize::MAX / 2).unwrap_or(NonZeroUsize::MIN);
        Self {
            lru: LruCache::new(cap),
            used_bytes: 0,
            max_bytes,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    fn get(&mut self, key: &K) -> Option<Arc<VideoFrame>> {
        if let Some(val) = self.lru.get(key) {
            self.hits = self.hits.saturating_add(1);
            Some(Arc::clone(val))
        } else {
            self.misses = self.misses.saturating_add(1);
            None
        }
    }

    fn insert(&mut self, key: K, frame: Arc<VideoFrame>) -> bool {
        let size = frame.byte_len();
        if size > self.max_bytes {
            return false;
        }
        if let Some(prev) = self.lru.pop(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(prev.byte_len());
        }
        while self.used_bytes.saturating_add(size) > self.max_bytes {
            if let Some((_, evicted)) = self.lru.pop_lru() {
                self.used_bytes = self.used_bytes.saturating_sub(evicted.byte_len());
                self.evictions = self.evictions.saturating_add(1);
            } else {
                break;
            }
        }
        self.lru.put(key, frame);
        self.used_bytes = self.used_bytes.saturating_add(size);
        true
    }

    fn remove(&mut self, key: &K) -> Option<Arc<VideoFrame>> {
        let removed = self.lru.pop(key)?;
        self.used_bytes = self.used_bytes.saturating_sub(removed.byte_len());
        Some(removed)
    }

    fn trim(&mut self, pressure: MemoryPressure) -> usize {
        match pressure {
            MemoryPressure::Normal => 0,
            MemoryPressure::Moderate => {
                if self.lru.is_empty() {
                    return 0;
                }
                let target_bytes = self.used_bytes / 2;
                let target_entries = self.lru.len() / 2;
                let mut evicted_count = 0usize;
                while self.used_bytes > target_bytes || self.lru.len() > target_entries {
                    if let Some((_, evicted)) = self.lru.pop_lru() {
                        self.used_bytes = self.used_bytes.saturating_sub(evicted.byte_len());
                        self.evictions = self.evictions.saturating_add(1);
                        evicted_count += 1;
                    } else {
                        break;
                    }
                }
                evicted_count
            }
            MemoryPressure::Critical => {
                let count = self.lru.len();
                self.lru.clear();
                self.used_bytes = 0;
                self.evictions = self.evictions.saturating_add(count as u64);
                count
            }
        }
    }

    fn set_budget(&mut self, max_bytes: usize) -> usize {
        self.max_bytes = max_bytes;
        let mut evicted_count = 0usize;
        while self.used_bytes > self.max_bytes {
            if let Some((_, evicted)) = self.lru.pop_lru() {
                self.used_bytes = self.used_bytes.saturating_sub(evicted.byte_len());
                self.evictions = self.evictions.saturating_add(1);
                evicted_count += 1;
            } else {
                break;
            }
        }
        evicted_count
    }

    fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.lru.len(),
            used_bytes: self.used_bytes,
            max_bytes: self.max_bytes,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

/// Thread-safe byte-budgeted LRU cache for decoded video frames.
#[derive(Clone)]
pub struct FrameCache {
    inner: Arc<Mutex<ByteLruState<FrameKey>>>,
}

impl FrameCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ByteLruState::new(max_bytes))),
        }
    }

    pub fn get(&self, key: &FrameKey) -> Option<Arc<VideoFrame>> {
        self.inner.lock().get(key)
    }

    /// Inserts a frame, evicting least-recently-used frames if needed.
    /// Returns `false` if the single frame exceeds `max_bytes`.
    pub fn insert(&self, key: FrameKey, frame: Arc<VideoFrame>) -> bool {
        self.inner.lock().insert(key, frame)
    }

    pub fn remove(&self, key: &FrameKey) -> Option<Arc<VideoFrame>> {
        self.inner.lock().remove(key)
    }

    pub fn trim_memory(&self, pressure: MemoryPressure) -> usize {
        self.inner.lock().trim(pressure)
    }

    pub fn clear(&self) -> usize {
        self.trim_memory(MemoryPressure::Critical)
    }

    pub fn set_budget(&self, max_bytes: usize) -> usize {
        self.inner.lock().set_budget(max_bytes)
    }

    pub fn len(&self) -> usize {
        self.inner.lock().lru.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock().lru.is_empty()
    }

    pub fn used_bytes(&self) -> usize {
        self.inner.lock().used_bytes
    }

    pub fn max_bytes(&self) -> usize {
        self.inner.lock().max_bytes
    }

    pub fn stats(&self) -> CacheStats {
        self.inner.lock().stats()
    }
}

/// Thread-safe byte-budgeted LRU cache for downscaled timeline thumbnails.
#[derive(Clone)]
pub struct ThumbnailCache {
    inner: Arc<Mutex<ByteLruState<ThumbnailKey>>>,
}

impl ThumbnailCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ByteLruState::new(max_bytes))),
        }
    }

    pub fn get(&self, key: &ThumbnailKey) -> Option<Arc<VideoFrame>> {
        self.inner.lock().get(key)
    }

    pub fn insert(&self, key: ThumbnailKey, frame: Arc<VideoFrame>) -> bool {
        self.inner.lock().insert(key, frame)
    }

    pub fn remove(&self, key: &ThumbnailKey) -> Option<Arc<VideoFrame>> {
        self.inner.lock().remove(key)
    }

    pub fn trim_memory(&self, pressure: MemoryPressure) -> usize {
        self.inner.lock().trim(pressure)
    }

    pub fn clear(&self) -> usize {
        self.trim_memory(MemoryPressure::Critical)
    }

    pub fn set_budget(&self, max_bytes: usize) -> usize {
        self.inner.lock().set_budget(max_bytes)
    }

    pub fn len(&self) -> usize {
        self.inner.lock().lru.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock().lru.is_empty()
    }

    pub fn used_bytes(&self) -> usize {
        self.inner.lock().used_bytes
    }

    pub fn max_bytes(&self) -> usize {
        self.inner.lock().max_bytes
    }

    pub fn stats(&self) -> CacheStats {
        self.inner.lock().stats()
    }
}

/// Extraction request executed on the [`ThumbnailPool`].
#[derive(Debug, Clone)]
pub struct ThumbnailRequest {
    pub key: ThumbnailKey,
}

/// Dedicated `rayon` worker pool extracting and caching timeline thumbnails in parallel.
pub struct ThumbnailPool {
    pool: ThreadPool,
    cache: ThumbnailCache,
}

impl ThumbnailPool {
    pub fn new(cache: ThumbnailCache, num_threads: usize) -> MediaResult<Self> {
        let threads = num_threads.max(1);
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("kadr-thumb-{i}"))
            .build()
            .map_err(|e| {
                crate::error::MediaError::VideoCodec(format!("failed to build thumbnail pool: {e}"))
            })?;
        Ok(Self { pool, cache })
    }

    /// Downscales already-decoded frames in parallel and stores them in the thumbnail cache.
    pub fn generate_from_frames(
        &self,
        media_id: &str,
        frames: Vec<VideoFrame>,
        max_width: u32,
        max_height: u32,
    ) -> Vec<MediaResult<Arc<VideoFrame>>> {
        let cache = self.cache.clone();
        self.pool.install(|| {
            use rayon::prelude::*;
            frames
                .into_par_iter()
                .map(|frame| {
                    let thumb = frame.downscale_rgba(max_width, max_height)?;
                    let key =
                        ThumbnailKey::new(media_id, thumb.pts_us, thumb.width, thumb.height);
                    let arc = Arc::new(thumb);
                    cache.insert(key, Arc::clone(&arc));
                    Ok(arc)
                })
                .collect()
        })
    }

    /// Extracts thumbnails across `timestamps_us` in parallel using a caller-supplied decoder factory.
    pub fn extract_batch<F>(
        &self,
        media_id: &str,
        timestamps_us: &[i64],
        max_width: u32,
        max_height: u32,
        decoder_factory: F,
    ) -> Vec<MediaResult<Arc<VideoFrame>>>
    where
        F: Fn() -> MediaResult<Box<dyn VideoDecoder>> + Send + Sync,
    {
        let cache = self.cache.clone();
        self.pool.install(|| {
            use rayon::prelude::*;
            timestamps_us
                .par_iter()
                .map(|&pts_us| {
                    let mut decoder = decoder_factory()?;
                    let frame = decoder.decode_frame(pts_us)?;
                    let thumb = frame.downscale_rgba(max_width, max_height)?;
                    let key = ThumbnailKey::new(media_id, pts_us, thumb.width, thumb.height);
                    let arc = Arc::new(thumb);
                    cache.insert(key, Arc::clone(&arc));
                    Ok(arc)
                })
                .collect()
        })
    }

    /// Dispatches an asynchronous thumbnail generation job returning immediately.
    pub fn spawn_from_frame<C>(
        &self,
        media_id: String,
        frame: VideoFrame,
        max_width: u32,
        max_height: u32,
        on_done: C,
    ) where
        C: FnOnce(MediaResult<Arc<VideoFrame>>) + Send + 'static,
    {
        let cache = self.cache.clone();
        self.pool.spawn(move || {
            let result = frame.downscale_rgba(max_width, max_height).map(|thumb| {
                let key = ThumbnailKey::new(media_id, thumb.pts_us, thumb.width, thumb.height);
                let arc = Arc::new(thumb);
                cache.insert(key, Arc::clone(&arc));
                arc
            });
            on_done(result);
        });
    }

    /// Reference to the backing thumbnail cache.
    pub fn cache(&self) -> &ThumbnailCache {
        &self.cache
    }
}

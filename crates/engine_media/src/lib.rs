//! `engine_media` — Media decoding, caching, proxy/reverse management, on-demand AI model manager,
//! `.srt` subtitle parser/serializer, and watermark-free export pipeline for Kadr Studio.

pub mod cache;
pub mod codec;
pub mod content;
pub mod decoder_guard;
pub mod error;
pub mod export;
pub mod models;
pub mod proxy;

pub use cache::{
    CacheStats, CacheTier, FrameCache, FrameKey, MemoryPressure, ThumbnailCache, ThumbnailKey,
    ThumbnailPool, ThumbnailRequest,
};
pub use codec::{
    f16_to_f32, f32_to_f16, fit_dimensions, probe_media_file, probe_mp4_bytes, probe_wav_bytes,
    AudioBuffer, AudioDecoder, CodecBackendKind, EncoderConfig, MediaProbe, NativeCodecRegistry,
    NativeDecoderFactory, NativeEncoderFactory, PixelFormat, SimpleMp4Muxer,
    SymphoniaAudioDecoder, VideoDecoder, VideoEncoder, VideoFrame, WavWriter,
};
pub use content::{
    import_fonts_batch, import_fonts_batch_with_limit, inspect_font_bytes, parse_assets_manifest,
    parse_title_templates_json, serialize_title_templates_json, starter_font_catalog,
    starter_sticker_catalog, starter_title_templates, verify_downloaded_asset, AssetKind,
    AssetPackItem, AssetStoreCache, AssetUpdateInfo, AssetsManifest, BatchFontImportReport,
    FontCategory, FontEntry, FontMetadata, InstalledAssetPack, StickerEntry, TitleTemplate,
    MAX_FONT_UNCOMPRESSED_BYTES,
};
pub use decoder_guard::{
    DecodeRecoveryState, DecoderPool, SeekCoalescer, DEFAULT_MAX_DECODE_RETRIES,
    DEFAULT_MAX_HW_DECODERS,
};
pub use error::{MediaError, MediaResult};
pub use export::{
    estimate_file_size_mb, has_partial_file, ExportFps, ExportJob, ExportProgress, ExportReport,
    ExportResolution, ExportSettings, ExportStage, VideoCodec,
};
pub use models::{
    compute_sha256_bytes, compute_sha256_file, format_srt_timestamp, parse_srt, parse_srt_file,
    parse_srt_timestamp, serialize_srt, split_words_into_cues, verify_model_file, write_srt_file,
    AlphaMask, EdgeAwareFallbackSegmenter, MaskCache, ModelEntry, ModelId, ModelManager,
    ModelStatus, SegmentationBackend, SubtitleCue, TranscriptWord, TranscriptionBackend,
};
pub use proxy::{
    ProxyManager, ProxyPolicy, ProxyRecord, ProxyResolution, ProxyStatus, ResolveMode,
    ReverseCacheManager, ReverseSegmentStatus,
};

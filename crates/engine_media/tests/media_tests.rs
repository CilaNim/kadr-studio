use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use engine_media::{
    compute_sha256_bytes, estimate_file_size_mb, f32_to_f16, has_partial_file, parse_srt,
    probe_media_file, probe_mp4_bytes, serialize_srt, split_words_into_cues, verify_model_file,
    AudioBuffer, AudioDecoder, CacheTier, CodecBackendKind, EdgeAwareFallbackSegmenter,
    EncoderConfig, ExportFps, ExportJob, ExportResolution, ExportSettings, ExportStage, FrameCache,
    FrameKey, MaskCache, MediaError, MediaProbe, MemoryPressure, ModelId, ModelManager,
    ModelStatus, NativeCodecRegistry, PixelFormat, ProxyManager, ProxyPolicy, ProxyResolution,
    ProxyStatus, ResolveMode, ReverseCacheManager, ReverseSegmentStatus, SegmentationBackend,
    SimpleMp4Muxer, SubtitleCue, SymphoniaAudioDecoder, ThumbnailCache, ThumbnailPool,
    TranscriptWord, VideoCodec, VideoDecoder, VideoEncoder, VideoFrame, WavWriter,
};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kadr_media_{prefix}_{nanos}_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn solid_rgba_frame(w: u32, h: u32, pts_us: i64, r: u8, g: u8, b: u8) -> VideoFrame {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        data.extend_from_slice(&[r, g, b, 255]);
    }
    VideoFrame::new_rgba8(w, h, pts_us, data).unwrap()
}

#[test]
fn lru_byte_budget_eviction_and_trim_memory() {
    // Each 4x4 RGBA8 frame = 64 bytes. Budget = 256 bytes (4 frames).
    let cache = FrameCache::new(256);

    for i in 0..4 {
        let key = FrameKey::new("clip1", i * 1000, CacheTier::Preview);
        assert!(cache.insert(key, Arc::new(solid_rgba_frame(4, 4, i * 1000, i as u8, 0, 0))));
    }
    assert_eq!(cache.len(), 4);
    assert_eq!(cache.used_bytes(), 256);

    // Touch frame 0 so frame 1 becomes LRU.
    let k0 = FrameKey::new("clip1", 0, CacheTier::Preview);
    assert!(cache.get(&k0).is_some());

    // Inserting frame 4 should evict frame 1 (LRU), keeping 0, 2, 3, 4.
    let k4 = FrameKey::new("clip1", 4000, CacheTier::Preview);
    assert!(cache.insert(k4, Arc::new(solid_rgba_frame(4, 4, 4000, 4, 0, 0))));
    assert_eq!(cache.len(), 4);
    assert_eq!(cache.used_bytes(), 256);
    assert!(cache.get(&FrameKey::new("clip1", 1000, CacheTier::Preview)).is_none());
    assert!(cache.get(&k0).is_some());

    // Oversized frame is cleanly rejected.
    let oversized = Arc::new(solid_rgba_frame(16, 16, 9999, 0, 0, 0)); // 1024 bytes > 256
    assert!(!cache.insert(FrameKey::new("big", 0, CacheTier::Preview), oversized));

    // Moderate trim evicts 50%.
    let evicted = cache.trim_memory(MemoryPressure::Moderate);
    assert_eq!(evicted, 2);
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.used_bytes(), 128);

    // Critical trim clears 100%.
    let cleared = cache.trim_memory(MemoryPressure::Critical);
    assert_eq!(cleared, 2);
    assert!(cache.is_empty());
    assert_eq!(cache.used_bytes(), 0);
    assert!(cache.stats().evictions >= 5);
}

#[test]
fn thumbnail_pool_populates_cache_in_parallel() {
    let cache = ThumbnailCache::new(1024 * 1024);
    let pool = ThumbnailPool::new(cache.clone(), 2).unwrap();
    let frames = vec![
        solid_rgba_frame(32, 32, 0, 255, 0, 0),
        solid_rgba_frame(32, 32, 100_000, 0, 255, 0),
        solid_rgba_frame(32, 32, 200_000, 0, 0, 255),
    ];
    let results = pool.generate_from_frames("m1", frames, 8, 8);
    assert_eq!(results.len(), 3);
    for res in results {
        let thumb = res.unwrap();
        assert_eq!(thumb.width, 8);
        assert_eq!(thumb.height, 8);
    }
    assert_eq!(cache.len(), 3);
}

#[test]
fn proxy_policy_uses_proxy_for_preview_and_always_original_for_export() {
    let dir = unique_temp_dir("proxy");
    let mgr = ProxyManager::new(
        dir.join("proxies"),
        ProxyPolicy {
            target_resolution: ProxyResolution::P720,
            ..ProxyPolicy::default()
        },
    );

    let orig_1080 = PathBuf::from("/media/clip_1080p.mp4");
    let orig_4k = PathBuf::from("/media/clip_4k.mp4");
    let orig_4k_portrait = PathBuf::from("/media/clip_4k_vert.mp4");
    let orig_1080_portrait = PathBuf::from("/media/clip_1080_vert.mp4");

    assert_eq!(
        mgr.register_source("hd", &orig_1080, 1920, 1080),
        ProxyStatus::NotNeeded
    );
    assert_eq!(
        mgr.register_source("hd_v", &orig_1080_portrait, 1080, 1920),
        ProxyStatus::NotNeeded
    );
    assert_eq!(
        mgr.register_source("uhd", &orig_4k, 3840, 2160),
        ProxyStatus::Pending
    );
    assert_eq!(
        mgr.register_source("uhd_v", &orig_4k_portrait, 2160, 3840),
        ProxyStatus::Pending
    );

    // Before proxy is ready, Preview falls back to original.
    assert_eq!(mgr.resolve_path("uhd", ResolveMode::Preview), Some(orig_4k.clone()));
    assert_eq!(mgr.resolve_path("uhd", ResolveMode::Export), Some(orig_4k.clone()));

    // Generate proxy container for UHD clip.
    let frames = vec![solid_rgba_frame(64, 36, 0, 10, 20, 30), solid_rgba_frame(64, 36, 33_333, 40, 50, 60)];
    let proxy_path = mgr.generate_proxy_from_frames("uhd", &frames, 30, 1).unwrap();
    assert!(proxy_path.exists());

    // Preview & Scrub use proxy, Export ALWAYS uses original full-res source.
    assert_eq!(mgr.resolve_path("uhd", ResolveMode::Preview), Some(proxy_path.clone()));
    assert_eq!(mgr.resolve_path("uhd", ResolveMode::Scrub), Some(proxy_path));
    assert_eq!(mgr.resolve_path("uhd", ResolveMode::Export), Some(orig_4k));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reverse_clip_cache_stores_reversed_segment() {
    let dir = unique_temp_dir("reverse");
    let mgr = ReverseCacheManager::new(&dir);
    let frames = vec![
        solid_rgba_frame(8, 8, 0, 1, 2, 3),
        solid_rgba_frame(8, 8, 33_333, 4, 5, 6),
        solid_rgba_frame(8, 8, 66_666, 7, 8, 9),
    ];

    let rev_path = mgr.reverse_and_store_frames("seg1", &frames, 30, 1).unwrap();
    assert!(rev_path.exists());

    match mgr.status("seg1") {
        Some(ReverseSegmentStatus::Ready {
            path,
            frame_count,
            duration_us,
        }) => {
            assert_eq!(path, rev_path);
            assert_eq!(frame_count, 3);
            assert_eq!(duration_us, 66_666);
        }
        other => panic!("unexpected status: {other:?}"),
    }

    let probe = probe_media_file(&rev_path).unwrap();
    assert_eq!(probe.width, 8);
    assert_eq!(probe.height, 8);
    assert_eq!(probe.fps_num, 30);

    mgr.clear_all();
    assert!(!rev_path.exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn srt_roundtrip_multiline_utf8_and_error_handling() {
    let cues = vec![
        SubtitleCue {
            index: 1,
            start_us: 1_250_000,
            end_us: 3_500_000,
            text: "Привет, мир!\nHello, Kadr Studio!".to_string(),
        },
        SubtitleCue {
            index: 2,
            start_us: 3_600_000,
            end_us: 65_010_000,
            text: "Вторая строка субтитров — 4K/60 FPS.".to_string(),
        },
    ];

    let serialized = serialize_srt(&cues);
    assert!(serialized.contains("00:00:01,250 --> 00:00:03,500"));
    assert!(serialized.contains("00:01:05,010"));

    let parsed = parse_srt(&serialized).unwrap();
    assert_eq!(parsed, cues);

    // BOM + CRLF support
    let with_bom_crlf = format!("\u{feff}{}", serialized.replace('\n', "\r\n"));
    assert_eq!(parse_srt(&with_bom_crlf).unwrap(), cues);

    // Invalid timestamp rejected
    let bad_ts = "1\n00:00:99,000 --> 00:01:00,000\nOops\n";
    assert!(matches!(parse_srt(bad_ts), Err(MediaError::InvalidSrt { line: 2, .. })));

    // Missing arrow rejected
    let missing_arrow = "1\n00:00:01,000 - 00:00:02,000\nOops\n";
    assert!(matches!(parse_srt(missing_arrow), Err(MediaError::InvalidSrt { .. })));

    // Reversed timestamps rejected
    let reversed = "1\n00:00:05,000 --> 00:00:02,000\nBackwards\n";
    assert!(matches!(parse_srt(reversed), Err(MediaError::InvalidSrt { .. })));

    // Word phrase splitting with UTF-8 Cyrillic characters
    let words = vec![
        TranscriptWord { text: "Привет".into(), start_us: 0, end_us: 400_000, confidence: 0.99 },
        TranscriptWord { text: "мир".into(), start_us: 400_000, end_us: 800_000, confidence: 0.98 },
        TranscriptWord { text: "видеомонтаж".into(), start_us: 900_000, end_us: 1_500_000, confidence: 0.95 },
    ];
    let split = split_words_into_cues(&words, 12, 2_000_000);
    assert_eq!(split.len(), 2);
    assert_eq!(split[0].text, "Привет мир");
    assert_eq!(split[1].text, "видеомонтаж");
}

#[test]
fn model_manager_sha256_verification_and_offline_import() {
    let dir = unique_temp_dir("models");
    let models_dir = dir.join("managed");
    let staging_dir = dir.join("downloads");
    fs::create_dir_all(&staging_dir).unwrap();

    let payload = b"fake-onnx-model-weights-for-unit-test-123456";
    let expected_hash = compute_sha256_bytes(payload);
    let src_file = staging_dir.join("rvm-mobilenetv3.onnx");
    fs::write(&src_file, payload).unwrap();

    let mut mgr = ModelManager::new(&models_dir);
    // Registry contains the 3 required Pro AI models.
    assert!(mgr.get_entry(&ModelId::WhisperTiny).is_some());
    assert!(mgr.get_entry(&ModelId::WhisperBase).is_some());
    assert!(mgr.get_entry(&ModelId::RvmMobileNetV3).is_some());

    // Override expected hash for test fixture.
    let mut entry = mgr.get_entry(&ModelId::RvmMobileNetV3).unwrap().clone();
    entry.expected_sha256 = expected_hash.clone();
    mgr.register_entry(entry);

    assert_eq!(mgr.status(&ModelId::RvmMobileNetV3).unwrap(), ModelStatus::NotInstalled);

    // Direct SHA-256 verification succeeds with uppercase hex too.
    assert_eq!(
        verify_model_file(&src_file, &expected_hash.to_ascii_uppercase()).unwrap(),
        expected_hash
    );

    // Wrong checksum rejected.
    let wrong_hash = "0".repeat(64);
    assert!(matches!(
        verify_model_file(&src_file, &wrong_hash),
        Err(MediaError::ChecksumMismatch { .. })
    ));

    // Path traversal rejected.
    let traversal = PathBuf::from("../evil/rvm-mobilenetv3.onnx");
    assert!(matches!(
        mgr.import_offline_model(&traversal, &ModelId::RvmMobileNetV3),
        Err(MediaError::InvalidPath(_))
    ));

    // Valid offline import installs atomically and verifies as Installed.
    let installed_path = mgr
        .import_offline_model(&src_file, &ModelId::RvmMobileNetV3)
        .unwrap();
    assert!(installed_path.exists());
    assert!(matches!(
        mgr.status(&ModelId::RvmMobileNetV3).unwrap(),
        ModelStatus::Installed { .. }
    ));

    // Tampering marks model as Corrupted.
    fs::write(&installed_path, b"corrupted-bytes").unwrap();
    assert!(matches!(
        mgr.status(&ModelId::RvmMobileNetV3).unwrap(),
        ModelStatus::Corrupted { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_size_estimation_and_safe_cancellation_cleanup() {
    let dir = unique_temp_dir("export");
    let out_path = dir.join("final_4k.mp4");
    let settings = ExportSettings::new(
        ExportResolution::K4,
        ExportFps::Fps60,
        VideoCodec::H264,
        &out_path,
    );
    assert_eq!(ExportResolution::K4.dimensions(), (3840, 2160));
    assert_eq!(ExportFps::Fps60.as_f64(), 60.0);

    // 10 seconds at 70 Mbps video + 192 kbps audio + 1.5% overhead ≈ 89 MB
    let est_mb = estimate_file_size_mb(&settings, 10_000_000);
    assert!(est_mb > 80.0 && est_mb < 100.0, "est_mb={est_mb}");
    assert_eq!(estimate_file_size_mb(&settings, 0), 0.0);

    // Test safe cancellation mid-export cleans up partial file.
    let cancel = Arc::new(AtomicBool::new(false));
    let job = ExportJob::new(settings.clone(), 1_000_000, Arc::clone(&cancel));
    let mut stages = Vec::new();
    let res = job.run_with_callback(
        None,
        |p| stages.push(p.stage),
        |idx, pts| {
            if idx == 3 {
                cancel.store(true, Ordering::Release);
            }
            Ok(solid_rgba_frame(16, 16, pts, idx as u8, 100, 200))
        },
    );
    assert!(matches!(res, Err(MediaError::Cancelled)));
    assert!(!out_path.exists());
    assert!(!has_partial_file(&out_path));
    assert_eq!(stages.last().copied(), Some(ExportStage::Cancelled));

    // Successful export produces valid MP4 probed cleanly.
    let small_out = dir.join("ok.mp4");
    let small_settings = ExportSettings::new(
        ExportResolution::P720,
        ExportFps::Fps30,
        VideoCodec::H265,
        &small_out,
    );
    let ok_job = ExportJob::new(small_settings, 200_000, Arc::new(AtomicBool::new(false)));
    let report = ok_job
        .run_with_callback(
            None,
            |_| {},
            |idx, pts| Ok(solid_rgba_frame(8, 8, pts, idx as u8, 0, 255)),
        )
        .unwrap();
    assert_eq!(report.frames_written, 6);
    assert!(small_out.exists());
    assert!(!has_partial_file(&small_out));

    let probed = probe_media_file(&small_out).unwrap();
    assert_eq!(probed.width, 1280);
    assert_eq!(probed.height, 720);
    assert_eq!(probed.codec_name, "h265");
    assert_eq!(probed.fps_num, 30);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wav_roundtrip_via_symphonia_decoder_and_mp4_probe() {
    let dir = unique_temp_dir("symphonia");
    let wav_path = dir.join("tone.wav");

    let sample_rate = 16_000u32;
    let channels = 1u16;
    let mut writer = WavWriter::create(&wav_path, sample_rate, channels).unwrap();
    let samples: Vec<f32> = (0..1600)
        .map(|i| ((i as f32) * 440.0 * std::f32::consts::TAU / sample_rate as f32).sin() * 0.5)
        .collect();
    writer.write_samples(&samples).unwrap();
    writer.finish().unwrap();

    let mut decoder = SymphoniaAudioDecoder::open_path(&wav_path).unwrap();
    assert_eq!(decoder.sample_rate(), sample_rate);
    assert_eq!(decoder.channels(), channels);
    let decoded = decoder.decode_all().unwrap();
    assert_eq!(decoded.samples.len(), 1600);

    let ranged = decoder.decode_range(10_000, 30_000).unwrap();
    assert_eq!(ranged.frame_count(), 320);

    let mp4_path = dir.join("test.mp4");
    let mut mux = SimpleMp4Muxer::create(&mp4_path, 1920, 1080, 24, 1, "h264", true).unwrap();
    mux.write_video_sample(&[1, 2, 3, 4]).unwrap();
    mux.write_audio_buffer(&AudioBuffer::new(48_000, 2, 0, vec![0.0; 96]))
        .unwrap();
    mux.finish().unwrap();

    let bytes = fs::read(&mp4_path).unwrap();
    let probe = probe_mp4_bytes(&bytes).unwrap();
    assert_eq!(probe.width, 1920);
    assert_eq!(probe.height, 1080);
    assert_eq!(probe.codec_name, "h264");
    assert!(probe.has_audio);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn video_frame_conversions_and_fallback_segmenter() {
    // NV12 -> RGBA8
    let nv12 = VideoFrame::new_nv12(4, 4, 0, vec![128u8; 4 * 4 + 4 * 2]).unwrap();
    let rgba = nv12.to_rgba8().unwrap();
    assert_eq!(rgba.format, PixelFormat::Rgba8);
    assert_eq!(rgba.byte_len(), 64);

    // LinearF16 -> RGBA8
    let mut f16_bytes = Vec::with_capacity(4 * 4 * 8);
    for _ in 0..16 {
        for val in [1.0f32, 0.0, 0.0, 1.0] {
            f16_bytes.extend_from_slice(&f32_to_f16(val).to_le_bytes());
        }
    }
    let lf16 = VideoFrame::new_linear_f16(4, 4, 0, f16_bytes).unwrap();
    let rgba_from_f16 = lf16.to_rgba8().unwrap();
    assert_eq!(rgba_from_f16.data[0], 255);
    assert_eq!(rgba_from_f16.data[1], 0);
    assert_eq!(rgba_from_f16.data[3], 255);

    // Edge-aware fallback segmenter separates bright center from dark border
    let mut img = vec![0u8; 10 * 10 * 4];
    for y in 0..10 {
        for x in 0..10 {
            let idx = (y * 10 + x) * 4;
            let is_fg = (3..7).contains(&x) && (3..7).contains(&y);
            let c = if is_fg { 240u8 } else { 15u8 };
            img[idx] = c;
            img[idx + 1] = c;
            img[idx + 2] = c;
            img[idx + 3] = 255;
        }
    }
    let frame = VideoFrame::new_rgba8(10, 10, 500, img).unwrap();
    let seg = EdgeAwareFallbackSegmenter::default();
    let mask = seg.segment_frame(&frame).unwrap();
    assert!(mask.data[5 * 10 + 5] > 200);
    assert!(mask.data[0] < 30);

    let dir = unique_temp_dir("masks");
    let mask_cache = MaskCache::new(4, Some(dir.clone()));
    mask_cache.insert("clip", mask.clone()).unwrap();
    assert_eq!(mask_cache.get("clip", 500).unwrap().as_ref(), &mask);
    let _ = fs::remove_dir_all(&dir);
}

struct DummyDecoder(MediaProbe);
impl VideoDecoder for DummyDecoder {
    fn probe(&self) -> &MediaProbe {
        &self.0
    }
    fn decode_frame(&mut self, pts_us: i64) -> engine_media::MediaResult<VideoFrame> {
        Ok(solid_rgba_frame(2, 2, pts_us, 1, 2, 3))
    }
    fn decode_next(&mut self) -> engine_media::MediaResult<Option<VideoFrame>> {
        Ok(None)
    }
    fn seek(&mut self, _pts_us: i64) -> engine_media::MediaResult<()> {
        Ok(())
    }
}

struct DummyEncoder;
impl VideoEncoder for DummyEncoder {
    fn encode_frame(&mut self, _frame: &VideoFrame) -> engine_media::MediaResult<()> {
        Ok(())
    }
    fn encode_audio(&mut self, _audio: &AudioBuffer) -> engine_media::MediaResult<()> {
        Ok(())
    }
    fn finish(&mut self) -> engine_media::MediaResult<()> {
        Ok(())
    }
}

#[test]
fn native_codec_registry_hooks_android_and_ios() {
    let reg = NativeCodecRegistry::new();
    reg.register_decoder(
        "avc1",
        CodecBackendKind::AndroidMediaCodec,
        Arc::new(|_| {
            Ok(Box::new(DummyDecoder(MediaProbe {
                duration_us: 1_000_000,
                width: 2,
                height: 2,
                fps_num: 30,
                fps_den: 1,
                has_audio: false,
                codec_name: "h264".into(),
                bitrate_bps: 1000,
            })))
        }),
    );
    reg.register_encoder(
        "hevc",
        CodecBackendKind::IosVideoToolbox,
        Arc::new(|_| Ok(Box::new(DummyEncoder))),
    );

    assert_eq!(reg.decoder_backend("h264"), Some(CodecBackendKind::AndroidMediaCodec));
    assert_eq!(reg.encoder_backend("h265"), Some(CodecBackendKind::IosVideoToolbox));

    let dec = reg.create_decoder("H.264", PathBuf::from("a.mp4").as_path()).unwrap();
    assert_eq!(dec.probe().width, 2);

    let enc_cfg = EncoderConfig {
        width: 1920,
        height: 1080,
        fps_num: 30,
        fps_den: 1,
        codec_name: "hvc1".into(),
        video_bitrate_bps: 12_000_000,
        audio_bitrate_bps: 192_000,
        output_path: "out.mp4".into(),
    };
    assert!(reg.create_encoder(&enc_cfg).is_ok());
}

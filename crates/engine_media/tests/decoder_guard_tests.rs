use engine_media::{
    DecodeRecoveryState, DecoderPool, PixelFormat, SeekCoalescer, VideoFrame,
    DEFAULT_MAX_DECODE_RETRIES, DEFAULT_MAX_HW_DECODERS,
};

#[test]
fn seek_coalescer_keeps_latest_and_clamps_bounds() {
    let coalescer = SeekCoalescer::new();
    assert!(!coalescer.has_pending());
    assert_eq!(coalescer.take_latest(), None);

    // Burst of seeks keeps only the latest clamped timestamp.
    assert_eq!(coalescer.request_seek(500_000, 10_000_000), 500_000);
    assert_eq!(coalescer.request_seek(-200_000, 10_000_000), 0);
    assert_eq!(coalescer.request_seek(99_000_000, 10_000_000), 10_000_000);
    assert_eq!(coalescer.request_seek(3_250_000, 10_000_000), 3_250_000);
    assert!(coalescer.has_pending());
    assert_eq!(coalescer.take_latest(), Some(3_250_000));
    assert!(!coalescer.has_pending());
    assert_eq!(coalescer.take_latest(), None);

    // Zero or negative duration always clamps safely to 0.
    assert_eq!(coalescer.request_seek(5_000, 0), 0);
    assert_eq!(coalescer.take_latest(), Some(0));
    assert_eq!(coalescer.request_seek(5_000, -1_000), 0);
    assert_eq!(coalescer.take_latest(), Some(0));
}

#[test]
fn decoder_pool_enforces_max_three_lru_and_releases_inactive() {
    assert_eq!(DEFAULT_MAX_HW_DECODERS, 3);
    let pool = DecoderPool::default();

    assert!(pool.open_or_touch("clip_a").is_empty());
    assert!(pool.open_or_touch("clip_b").is_empty());
    assert!(pool.open_or_touch("clip_c").is_empty());
    assert_eq!(pool.active_count(), 3);

    // Touch clip_a so clip_b becomes the least-recently-used decoder.
    assert!(pool.open_or_touch("clip_a").is_empty());
    let evicted = pool.open_or_touch("clip_d");
    assert_eq!(evicted, vec!["clip_b".to_string()]);
    assert_eq!(pool.active_count(), 3);
    assert_eq!(pool.active_ids(), vec!["clip_c", "clip_a", "clip_d"]);

    // Release inactive keeps only specified active IDs.
    let released = pool.release_inactive(&["clip_d"]);
    assert_eq!(released, vec!["clip_c", "clip_a"]);
    assert_eq!(pool.active_ids(), vec!["clip_d"]);

    assert!(pool.release_clip("clip_d"));
    assert!(!pool.release_clip("clip_d"));
    assert_eq!(pool.active_count(), 0);
}

#[test]
fn decode_recovery_state_retries_bounded_and_resets_on_success() {
    let mut state = DecodeRecoveryState::default();
    assert_eq!(state.max_retries(), DEFAULT_MAX_DECODE_RETRIES);
    assert!(!state.is_exhausted());

    assert_eq!(state.record_error(1_500_000, 5_000_000), Some(1_500_000));
    assert_eq!(state.record_error(-100, 5_000_000), Some(0));
    assert_eq!(state.consecutive_errors(), 2);

    // Success resets consecutive error counter.
    state.record_success();
    assert_eq!(state.consecutive_errors(), 0);

    // Exhaust all retries.
    assert_eq!(state.record_error(2_000_000, 5_000_000), Some(2_000_000));
    assert_eq!(state.record_error(9_000_000, 5_000_000), Some(5_000_000));
    assert_eq!(state.record_error(1_000_000, 0), Some(0));
    assert_eq!(state.record_error(1_000_000, 5_000_000), None);
    assert!(state.is_exhausted());

    state.reset();
    assert!(!state.is_exhausted());
}

#[test]
fn strided_rgba8_strips_row_padding() {
    let width = 3u32;
    let height = 2u32;
    let stride = 16usize; // 4 bytes padding per row (3 * 4 = 12)
    let mut src = vec![0xEEu8; stride * height as usize];

    // Row 0 pixels
    src[0..12].copy_from_slice(&[
        10, 20, 30, 255, // (0,0)
        40, 50, 60, 255, // (1,0)
        70, 80, 90, 255, // (2,0)
    ]);
    // Row 1 pixels
    src[16..28].copy_from_slice(&[
        11, 21, 31, 255, // (0,1)
        41, 51, 61, 255, // (1,1)
        71, 81, 91, 255, // (2,1)
    ]);

    let frame = VideoFrame::from_rgba8_strided(width, height, stride, 42_000, &src).unwrap();
    assert_eq!(frame.format, PixelFormat::Rgba8);
    assert_eq!(frame.byte_len(), 24);
    assert_eq!(frame.pts_us, 42_000);
    assert_eq!(&frame.data[0..4], &[10, 20, 30, 255]);
    assert_eq!(&frame.data[12..16], &[11, 21, 31, 255]);

    // Stride smaller than row bytes rejected.
    assert!(VideoFrame::from_rgba8_strided(width, height, 8, 0, &src).is_err());
    // Truncated buffer rejected.
    assert!(VideoFrame::from_rgba8_strided(width, height, stride, 0, &src[..20]).is_err());
}

#[test]
fn strided_nv12_and_yuv420p_strip_padding_and_interleave_chroma() {
    let width = 4u32;
    let height = 2u32;

    // Padded NV12: Y stride 8, UV stride 8
    let mut nv12_y = vec![0xAAu8; 8 * 2];
    nv12_y[0..4].copy_from_slice(&[16, 17, 18, 19]);
    nv12_y[8..12].copy_from_slice(&[20, 21, 22, 23]);
    let mut nv12_uv = vec![0xBBu8; 8];
    nv12_uv[0..4].copy_from_slice(&[128, 129, 130, 131]);

    let nv12 =
        VideoFrame::from_nv12_strided(width, height, 8, 8, 1000, &nv12_y, &nv12_uv).unwrap();
    assert_eq!(nv12.format, PixelFormat::Nv12);
    assert_eq!(nv12.byte_len(), 12);
    assert_eq!(
        nv12.data,
        vec![16, 17, 18, 19, 20, 21, 22, 23, 128, 129, 130, 131]
    );
    assert!(nv12.to_rgba8().is_ok());

    // Padded YUV420p: Y stride 6, U stride 5, V stride 5
    let mut y = vec![0xCCu8; 6 * 2];
    y[0..4].copy_from_slice(&[16, 17, 18, 19]);
    y[6..10].copy_from_slice(&[20, 21, 22, 23]);
    let mut u = vec![0xDDu8; 5];
    u[0..2].copy_from_slice(&[128, 130]);
    let mut v = vec![0xEEu8; 5];
    v[0..2].copy_from_slice(&[129, 131]);

    let i420_as_nv12 =
        VideoFrame::from_yuv420p_strided(width, height, 6, 5, 5, 1000, &y, &u, &v).unwrap();
    assert_eq!(i420_as_nv12.data, nv12.data);

    // Odd dimensions rejected for NV12 and YUV420p.
    assert!(VideoFrame::from_nv12_strided(3, 2, 8, 8, 0, &nv12_y, &nv12_uv).is_err());
    assert!(VideoFrame::from_yuv420p_strided(3, 2, 6, 5, 5, 0, &y, &u, &v).is_err());

    // Tight last row buffer (no trailing stride padding after last row) accepted.
    let tight_y = &nv12_y[0..12]; // 8 * 1 + 4
    let tight_uv = &nv12_uv[0..4]; // 8 * 0 + 4
    let tight =
        VideoFrame::from_nv12_strided(width, height, 8, 8, 2000, tight_y, tight_uv).unwrap();
    assert_eq!(tight.data, nv12.data);
}

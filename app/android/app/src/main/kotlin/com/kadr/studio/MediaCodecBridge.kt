package com.kadr.studio

import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import android.os.Build
import android.view.Surface
import io.flutter.embedding.engine.renderer.FlutterRenderer
import io.flutter.view.TextureRegistry
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Hardware H.264 / H.265 decode and encode bridge backed by Android MediaCodec
 * and Flutter SurfaceTexture for zero-copy preview presentation.
 */
class MediaCodecBridge(private val renderer: FlutterRenderer) {
    private var textureEntry: TextureRegistry.SurfaceTextureEntry? = null
    private var previewSurface: Surface? = null
    private var activeDecoder: MediaCodec? = null
    private var activeEncoder: MediaCodec? = null
    private val cancelRequested = AtomicBoolean(false)

    fun createPreviewSurfaceTexture(): Long {
        releasePreviewSurfaceTexture()
        val entry = renderer.createSurfaceTexture()
        textureEntry = entry
        previewSurface = Surface(entry.surfaceTexture())
        return entry.id()
    }

    fun getPreviewSurfaceTexture(): SurfaceTexture? = textureEntry?.surfaceTexture()

    fun releasePreviewSurfaceTexture() {
        previewSurface?.release()
        previewSurface = null
        textureEntry?.release()
        textureEntry = null
    }

    fun supportedHardwareCodecs(): Map<String, Boolean> {
        val list = MediaCodecList(MediaCodecList.REGULAR_CODECS)
        var avcDecode = false
        var hevcDecode = false
        var avcEncode = false
        var hevcEncode = false

        for (info in list.codecInfos) {
            val isHardware = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                info.isHardwareAccelerated
            } else {
                val lower = info.name.lowercase()
                !lower.startsWith("omx.google.") && !lower.startsWith("c2.android.")
            }
            if (!isHardware) continue
            for (mime in info.supportedTypes) {
                when {
                    mime.equals(MediaFormat.MIMETYPE_VIDEO_AVC, true) -> {
                        if (info.isEncoder) avcEncode = true else avcDecode = true
                    }
                    mime.equals(MediaFormat.MIMETYPE_VIDEO_HEVC, true) -> {
                        if (info.isEncoder) hevcEncode = true else hevcDecode = true
                    }
                }
            }
        }
        return mapOf(
            "avc_decode" to avcDecode,
            "hevc_decode" to hevcDecode,
            "avc_encode" to avcEncode,
            "hevc_encode" to hevcEncode,
        )
    }

    /**
     * Configures a hardware decoder outputting directly to the preview Surface.
     */
    fun openHardwareDecoder(inputPath: String): Pair<MediaExtractor, MediaCodec>? {
        val surface = previewSurface ?: return null
        val extractor = MediaExtractor()
        extractor.setDataSource(inputPath)
        val trackIndex = (0 until extractor.trackCount).firstOrNull { idx ->
            val mime = extractor.getTrackFormat(idx).getString(MediaFormat.KEY_MIME) ?: ""
            mime.startsWith("video/")
        } ?: run {
            extractor.release()
            return null
        }

        extractor.selectTrack(trackIndex)
        val format = extractor.getTrackFormat(trackIndex)
        val mime = format.getString(MediaFormat.KEY_MIME) ?: run {
            extractor.release()
            return null
        }

        val decoder = MediaCodec.createDecoderByType(mime)
        decoder.configure(format, surface, null, 0)
        decoder.start()
        activeDecoder = decoder
        return extractor to decoder
    }

    /**
     * Creates a hardware H.264/H.265 encoder writing to an MP4 muxer.
     */
    fun createHardwareEncoder(
        outputPath: String,
        width: Int,
        height: Int,
        fps: Int,
        bitrateBps: Int,
        hevc: Boolean,
    ): Pair<MediaCodec, MediaMuxer> {
        cancelRequested.set(false)
        val mime = if (hevc) MediaFormat.MIMETYPE_VIDEO_HEVC else MediaFormat.MIMETYPE_VIDEO_AVC
        val format = MediaFormat.createVideoFormat(mime, width, height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps)
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
        }
        val encoder = MediaCodec.createEncoderByType(mime)
        encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        encoder.start()
        val muxer = MediaMuxer(outputPath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        activeEncoder = encoder
        return encoder to muxer
    }

    fun drainEncoder(
        encoder: MediaCodec,
        muxer: MediaMuxer,
        bufferInfo: MediaCodec.BufferInfo,
        trackIndexRef: IntArray,
        muxerStartedRef: BooleanArray,
    ) {
        while (!cancelRequested.get()) {
            val outputIndex = encoder.dequeueOutputBuffer(bufferInfo, 10_000L)
            when {
                outputIndex == MediaCodec.INFO_TRY_AGAIN_LATER -> break
                outputIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                    if (!muxerStartedRef[0]) {
                        trackIndexRef[0] = muxer.addTrack(encoder.outputFormat)
                        muxer.start()
                        muxerStartedRef[0] = true
                    }
                }
                outputIndex >= 0 -> {
                    val encoded: ByteBuffer = encoder.getOutputBuffer(outputIndex) ?: break
                    if ((bufferInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0) {
                        bufferInfo.size = 0
                    }
                    if (bufferInfo.size > 0 && muxerStartedRef[0]) {
                        encoded.position(bufferInfo.offset)
                        encoded.limit(bufferInfo.offset + bufferInfo.size)
                        muxer.writeSampleData(trackIndexRef[0], encoded, bufferInfo)
                    }
                    encoder.releaseOutputBuffer(outputIndex, false)
                    if ((bufferInfo.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break
                }
            }
        }
    }

    fun cancelAndCleanup(partialOutputPath: String?) {
        cancelRequested.set(true)
        runCatching { activeEncoder?.stop() }
        runCatching { activeEncoder?.release() }
        activeEncoder = null
        if (!partialOutputPath.isNullOrBlank()) {
            runCatching { File(partialOutputPath).delete() }
        }
    }

    fun releaseAll() {
        runCatching { activeDecoder?.stop() }
        runCatching { activeDecoder?.release() }
        activeDecoder = null
        runCatching { activeEncoder?.stop() }
        runCatching { activeEncoder?.release() }
        activeEncoder = null
        releasePreviewSurfaceTexture()
    }
}

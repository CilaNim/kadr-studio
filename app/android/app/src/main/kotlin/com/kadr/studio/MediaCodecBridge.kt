package com.kadr.studio

import android.content.Context
import android.graphics.SurfaceTexture
import android.media.AudioAttributes
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.media.MediaMuxer
import android.media.MediaPlayer
import android.media.PlaybackParams
import android.net.Uri
import android.os.Build
import android.util.Log
import android.view.Surface
import io.flutter.embedding.engine.renderer.FlutterRenderer
import io.flutter.view.TextureRegistry
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Hardware H.264 / H.265 decode, preview playback, and encode bridge backed by
 * Android MediaCodec / MediaPlayer and Flutter SurfaceTexture for zero-copy preview.
 */
class MediaCodecBridge(
    private val context: Context,
    private val renderer: FlutterRenderer,
) {
    private var textureEntry: TextureRegistry.SurfaceTextureEntry? = null
    private var previewSurface: Surface? = null
    private var activeDecoder: MediaCodec? = null
    private var activeEncoder: MediaCodec? = null
    private var videoPlayer: MediaPlayer? = null
    private var currentVideoPath: String? = null
    private var videoPrepared = false
    private var videoDurationMs = 0
    private var pendingSeekMs: Int? = null
    private var seekInFlight = false
    private var errorRetryCount = 0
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
        releaseVideoPlayer()
        previewSurface?.release()
        previewSurface = null
        textureEntry?.release()
        textureEntry = null
    }

    /**
     * Copies `content://` URIs into persistent `filesDir/projects/<projectId>/media`
     * so native decoders and Rust (`std::fs`) can open them safely across restarts.
     */
    fun importAndProbeMedia(uriString: String, projectId: String = "default"): Map<String, Any> {
        val (localFile, relativePath) = resolveToPersistentFile(uriString, projectId)
        var durationUs = 0L
        var width = 0
        var height = 0

        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(localFile.absolutePath)
            val durMs = retriever
                .extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)
                ?.toLongOrNull() ?: 0L
            durationUs = durMs * 1000L
            width = retriever
                .extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)
                ?.toIntOrNull() ?: 0
            height = retriever
                .extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)
                ?.toIntOrNull() ?: 0
        } catch (e: Exception) {
            Log.e("[DECODER]", "MediaMetadataRetriever failed for ${localFile.absolutePath}: ${e.message}", e)
        } finally {
            runCatching { retriever.release() }
        }

        return mapOf(
            "path" to localFile.absolutePath,
            "relative_path" to relativePath,
            "duration_us" to durationUs,
            "width" to width,
            "height" to height,
        )
    }

    private fun resolveToPersistentFile(uriString: String, projectId: String = "default"): Pair<File, String> {
        if (!uriString.startsWith("content://")) {
            val cleaned = uriString.removePrefix("file://")
            val f = File(cleaned)
            return f to f.name
        }
        val safeProj = projectId.replace(Regex("[^a-zA-Z0-9._-]"), "_").ifBlank { "default" }
        val mediaDir = File(context.filesDir, "projects/$safeProj/media").apply { mkdirs() }
        val uri = Uri.parse(uriString)
        val mime = runCatching { context.contentResolver.getType(uri) }.getOrNull()
        val ext = when {
            mime == null -> "mp4"
            mime.contains("mp3") || mime.contains("mpeg") -> "mp3"
            mime.contains("wav") -> "wav"
            mime.contains("m4a") || mime.contains("mp4a") -> "m4a"
            mime.contains("aac") -> "aac"
            mime.contains("flac") -> "flac"
            mime.contains("ogg") -> "ogg"
            mime.contains("webm") -> "webm"
            mime.contains("quicktime") -> "mov"
            mime.contains("jpeg") || mime.contains("jpg") -> "jpg"
            mime.contains("png") -> "png"
            else -> "mp4"
        }
        val hash = MessageDigest.getInstance("SHA-256")
            .digest(uriString.toByteArray())
            .joinToString("") { "%02x".format(it) }
            .take(16)
        val fileName = "$hash.$ext"
        val target = File(mediaDir, fileName)
        if (target.exists() && target.length() > 0L) {
            return target to "media/$fileName"
        }
        try {
            val input = context.contentResolver.openInputStream(uri)
                ?: throw IllegalStateException("ContentResolver returned null InputStream for $uriString")
            input.use { src ->
                FileOutputStream(target).use { dst ->
                    src.copyTo(dst)
                    dst.fd.sync()
                }
            }
        } catch (e: Exception) {
            Log.e("[MEDIA]", "Failed to copy content URI $uriString to persistent dir: ${e.message}", e)
            runCatching { target.delete() }
        }
        return target to "media/$fileName"
    }

    /**
     * Loads and renders a video file directly onto Flutter's preview SurfaceTexture.
     */
    fun loadVideo(
        path: String,
        positionMs: Int,
        speed: Float,
        volume: Float,
        muted: Boolean,
        playing: Boolean,
    ): Boolean {
        val surface = previewSurface
        if (surface == null) {
            Log.e("KadrMedia", "loadVideo skipped: previewSurface is null")
            return false
        }
        val resolvedPath = if (path.startsWith("content://")) {
            resolveToPersistentFile(path).first.absolutePath
        } else {
            path.removePrefix("file://")
        }
        val targetVol = if (muted) 0f else volume.coerceIn(0f, 1f)
        val targetSpeed = speed.coerceIn(0.1f, 8.0f)

        if (videoPrepared && currentVideoPath == resolvedPath && videoPlayer != null) {
            val mp = videoPlayer!!
            runCatching {
                mp.setVolume(targetVol, targetVol)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    val params = mp.playbackParams
                    if (kotlin.math.abs(params.speed - targetSpeed) > 0.02f) {
                        params.speed = targetSpeed
                        mp.playbackParams = params
                    }
                }
                val driftMs = kotlin.math.abs(mp.currentPosition - positionMs)
                if (driftMs > 180) {
                    seekInternal(mp, positionMs)
                }
                if (playing && !mp.isPlaying) {
                    mp.start()
                } else if (!playing && mp.isPlaying) {
                    mp.pause()
                }
            }.onFailure { e ->
                Log.e("KadrMedia", "Failed to update active video player: ${e.message}", e)
                return false
            }
            return true
        }

        releaseVideoPlayer()
        return try {
            val mp = MediaPlayer().apply {
                setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                        .build()
                )
                setSurface(surface)
                setDataSource(resolvedPath)
                setOnErrorListener { _, what, extra ->
                    Log.e("[DECODER]", "MediaPlayer error what=$what extra=$extra for $resolvedPath")
                    if (errorRetryCount < 1) {
                        errorRetryCount++
                        // Keep previewSurface alive (Hold-Last-Valid-Frame) and reset/retry safely.
                        releaseVideoPlayer()
                        loadVideo(resolvedPath, positionMs, targetSpeed, targetVol, muted, false)
                    } else {
                        releaseVideoPlayer()
                    }
                    true
                }
                setOnSeekCompleteListener { player ->
                    seekInFlight = false
                    val next = pendingSeekMs
                    pendingSeekMs = null
                    if (next != null) {
                        seekInternal(player, next)
                    }
                }
                prepare()
                videoDurationMs = maxOf(0, duration)
                errorRetryCount = 0
                setVolume(targetVol, targetVol)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    val params = PlaybackParams().setSpeed(targetSpeed)
                    playbackParams = params
                }
                seekInternal(this, positionMs)
                if (playing) {
                    start()
                } else {
                    pause()
                }
            }
            videoPlayer = mp
            currentVideoPath = resolvedPath
            videoPrepared = true
            true
        } catch (e: Exception) {
            Log.e("KadrMedia", "Failed to prepare video player for $resolvedPath: ${e.message}", e)
            releaseVideoPlayer()
            false
        }
    }

    fun seekVideo(positionMs: Int) {
        val mp = videoPlayer ?: return
        if (!videoPrepared) return
        runCatching {
            seekInternal(mp, positionMs)
        }.onFailure { e ->
            Log.e("KadrMedia", "seekVideo failed ($positionMs ms): ${e.message}", e)
        }
    }

    fun playVideo(positionMs: Int, speed: Float, volume: Float, muted: Boolean) {
        val mp = videoPlayer ?: return
        if (!videoPrepared) return
        val targetVol = if (muted) 0f else volume.coerceIn(0f, 1f)
        val targetSpeed = speed.coerceIn(0.1f, 8.0f)
        runCatching {
            mp.setVolume(targetVol, targetVol)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                mp.playbackParams = mp.playbackParams.setSpeed(targetSpeed)
            }
            if (kotlin.math.abs(mp.currentPosition - positionMs) > 180) {
                seekInternal(mp, positionMs)
            }
            if (!mp.isPlaying) {
                mp.start()
            }
        }.onFailure { e ->
            Log.e("KadrMedia", "playVideo failed: ${e.message}", e)
        }
    }

    fun pauseVideo() {
        val mp = videoPlayer ?: return
        if (!videoPrepared) return
        runCatching {
            if (mp.isPlaying) {
                mp.pause()
            }
        }.onFailure { e ->
            Log.e("KadrMedia", "pauseVideo failed: ${e.message}", e)
        }
    }

    fun setVideoParams(speed: Float, volume: Float, muted: Boolean) {
        val mp = videoPlayer ?: return
        if (!videoPrepared) return
        val targetVol = if (muted) 0f else volume.coerceIn(0f, 1f)
        val targetSpeed = speed.coerceIn(0.1f, 8.0f)
        runCatching {
            mp.setVolume(targetVol, targetVol)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                val wasPlaying = mp.isPlaying
                mp.playbackParams = mp.playbackParams.setSpeed(targetSpeed)
                if (!wasPlaying && mp.isPlaying) {
                    mp.pause()
                }
            }
        }.onFailure { e ->
            Log.e("KadrMedia", "setVideoParams failed: ${e.message}", e)
        }
    }

    private fun seekInternal(mp: MediaPlayer, positionMs: Int) {
        val safeMs = if (videoDurationMs > 0) {
            positionMs.coerceIn(0, videoDurationMs)
        } else {
            maxOf(0, positionMs)
        }
        if (seekInFlight) {
            pendingSeekMs = safeMs
            return
        }
        seekInFlight = true
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                mp.seekTo(safeMs.toLong(), MediaPlayer.SEEK_CLOSEST)
            } else {
                mp.seekTo(safeMs)
                seekInFlight = false
            }
        } catch (e: Exception) {
            seekInFlight = false
            Log.e("KadrMedia", "[DECODER] seekTo failed ($safeMs ms): ${e.message}", e)
        }
    }

    private fun releaseVideoPlayer() {
        // Hold-Last-Valid-Frame: keep previewSurface intact across seeks, pauses, and errors.
        videoPrepared = false
        videoDurationMs = 0
        pendingSeekMs = null
        seekInFlight = false
        currentVideoPath = null
        runCatching { videoPlayer?.stop() }
        runCatching { videoPlayer?.release() }
        videoPlayer = null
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

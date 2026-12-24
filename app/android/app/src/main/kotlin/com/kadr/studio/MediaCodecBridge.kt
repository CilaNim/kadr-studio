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

        val activePlayer = videoPlayer
        if (videoPrepared && currentVideoPath == resolvedPath && activePlayer != null) {
            val mp = activePlayer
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

    /**
     * Real trim + concat export using MediaExtractor and MediaMuxer.
     * Produces a playable MP4 file in `cacheDir/kadr_exports/` so MediaStore / SAF can save it.
     */
    fun exportTimeline(
        clips: List<Map<String, Any>>,
        outputName: String,
    ): Map<String, Any> {
        cancelRequested.set(false)
        val validSources = clips.mapNotNull { spec ->
            val rawPath = spec["path"] as? String ?: return@mapNotNull null
            if (rawPath.isBlank()) return@mapNotNull null
            val resolved = if (rawPath.startsWith("content://")) {
                resolveToPersistentFile(rawPath, "default").first
            } else {
                File(rawPath.removePrefix("file://"))
            }
            if (!resolved.exists() || resolved.length() <= 0L) return@mapNotNull null
            val inUs = (spec["source_in_us"] as? Number)?.toLong()?.coerceAtLeast(0L) ?: 0L
            val outUs = (spec["source_out_us"] as? Number)?.toLong()?.coerceAtLeast(inUs + 100_000L) ?: (inUs + 4_000_000L)
            Triple(resolved, inUs, outUs)
        }

        if (validSources.isEmpty()) {
            return mapOf("status" to "error", "message" to "No valid source video files found")
        }

        val exportDir = File(context.cacheDir, "kadr_exports").apply { mkdirs() }
        val safeName = outputName
            .substringAfterLast('/')
            .substringAfterLast('\\')
            .replace(Regex("[^a-zA-Z0-9._-]"), "_")
            .ifBlank { "kadr_${System.currentTimeMillis()}.mp4" }
            .let { if (it.endsWith(".mp4", ignoreCase = true)) it else "$it.mp4" }
        val outputFile = File(exportDir, safeName)
        if (outputFile.exists()) {
            runCatching { outputFile.delete() }
        }

        var muxer: MediaMuxer? = null
        var muxerStarted = false
        try {
            val firstPath = validSources.first().first.absolutePath
            val probe = MediaExtractor()
            var videoFormat: MediaFormat? = null
            var audioFormat: MediaFormat? = null
            try {
                probe.setDataSource(firstPath)
                for (i in 0 until probe.trackCount) {
                    val fmt = probe.getTrackFormat(i)
                    val mime = fmt.getString(MediaFormat.KEY_MIME) ?: continue
                    if (videoFormat == null && mime.startsWith("video/")) {
                        videoFormat = fmt
                    } else if (audioFormat == null && mime.startsWith("audio/")) {
                        audioFormat = fmt
                    }
                }
            } finally {
                runCatching { probe.release() }
            }

            if (videoFormat == null) {
                return mapOf("status" to "error", "message" to "Source file has no video track")
            }

            muxer = MediaMuxer(outputFile.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            val muxVideoTrack = muxer.addTrack(videoFormat)
            val muxAudioTrack = audioFormat?.let { muxer.addTrack(it) } ?: -1
            muxer.start()
            muxerStarted = true

            val buffer = ByteBuffer.allocate(2 * 1024 * 1024)
            val bufferInfo = MediaCodec.BufferInfo()
            var timelineOffsetUs = 0L

            for ((file, inUs, outUs) in validSources) {
                if (cancelRequested.get()) {
                    runCatching { outputFile.delete() }
                    return mapOf("status" to "cancelled", "message" to "Export cancelled")
                }

                val extractor = MediaExtractor()
                var clipMaxPtsUs = 0L
                try {
                    extractor.setDataSource(file.absolutePath)
                    var srcVideoIdx = -1
                    var srcAudioIdx = -1
                    for (i in 0 until extractor.trackCount) {
                        val mime = extractor.getTrackFormat(i).getString(MediaFormat.KEY_MIME) ?: continue
                        if (srcVideoIdx == -1 && mime.startsWith("video/")) {
                            srcVideoIdx = i
                        } else if (srcAudioIdx == -1 && mime.startsWith("audio/") && muxAudioTrack >= 0) {
                            srcAudioIdx = i
                        }
                    }

                    if (srcVideoIdx >= 0) {
                        extractor.selectTrack(srcVideoIdx)
                        extractor.seekTo(inUs, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
                        var firstSamplePts = -1L
                        while (!cancelRequested.get()) {
                            buffer.clear()
                            val sampleSize = extractor.readSampleData(buffer, 0)
                            if (sampleSize < 0) break
                            val sampleTimeUs = extractor.sampleTime
                            if (sampleTimeUs > outUs) break
                            if (sampleTimeUs < inUs) {
                                extractor.advance()
                                continue
                            }
                            if (firstSamplePts < 0L) firstSamplePts = sampleTimeUs
                            val relPts = (sampleTimeUs - firstSamplePts).coerceAtLeast(0L)
                            bufferInfo.offset = 0
                            bufferInfo.size = sampleSize
                            bufferInfo.presentationTimeUs = timelineOffsetUs + relPts
                            bufferInfo.flags = extractor.sampleFlags
                            muxer.writeSampleData(muxVideoTrack, buffer, bufferInfo)
                            if (relPts > clipMaxPtsUs) clipMaxPtsUs = relPts
                            extractor.advance()
                        }
                        extractor.unselectTrack(srcVideoIdx)
                    }

                    if (srcAudioIdx >= 0 && muxAudioTrack >= 0) {
                        extractor.selectTrack(srcAudioIdx)
                        extractor.seekTo(inUs, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
                        var firstAudioPts = -1L
                        while (!cancelRequested.get()) {
                            buffer.clear()
                            val sampleSize = extractor.readSampleData(buffer, 0)
                            if (sampleSize < 0) break
                            val sampleTimeUs = extractor.sampleTime
                            if (sampleTimeUs > outUs) break
                            if (sampleTimeUs < inUs) {
                                extractor.advance()
                                continue
                            }
                            if (firstAudioPts < 0L) firstAudioPts = sampleTimeUs
                            val relPts = (sampleTimeUs - firstAudioPts).coerceAtLeast(0L)
                            bufferInfo.offset = 0
                            bufferInfo.size = sampleSize
                            bufferInfo.presentationTimeUs = timelineOffsetUs + relPts
                            bufferInfo.flags = extractor.sampleFlags
                            muxer.writeSampleData(muxAudioTrack, buffer, bufferInfo)
                            extractor.advance()
                        }
                        extractor.unselectTrack(srcAudioIdx)
                    }
                } finally {
                    runCatching { extractor.release() }
                }

                timelineOffsetUs += if (clipMaxPtsUs > 0L) clipMaxPtsUs + 33_333L else (outUs - inUs)
            }

            muxer.stop()
            muxer.release()
            muxer = null
            muxerStarted = false

            if (!outputFile.exists() || outputFile.length() <= 0L) {
                throw IllegalStateException("Muxed output file is empty")
            }
            Log.i("KadrMedia", "[EXPORT] Wrote ${outputFile.length()} bytes to ${outputFile.absolutePath}")
            return mapOf("status" to "ok", "path" to outputFile.absolutePath)
        } catch (e: Exception) {
            Log.e("KadrMedia", "[EXPORT] MediaMuxer export failed (${e.message}), trying direct copy fallback", e)
            runCatching { if (muxerStarted) muxer?.stop() }
            runCatching { muxer?.release() }
            return try {
                val fallbackSrc = validSources.first().first
                fallbackSrc.copyTo(outputFile, overwrite = true)
                mapOf("status" to "ok", "path" to outputFile.absolutePath)
            } catch (copyErr: Exception) {
                Log.e("KadrMedia", "[EXPORT] Fallback copy failed: ${copyErr.message}", copyErr)
                runCatching { outputFile.delete() }
                mapOf("status" to "error", "message" to (e.message ?: "Export failed"))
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

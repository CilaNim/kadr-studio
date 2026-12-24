package com.kadr.studio

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.media.PlaybackParams
import android.net.Uri
import android.os.Build
import android.util.Log
import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Low-latency 48 kHz stereo float audio bridge, multi-track playback synchronizer,
 * and voiceover WAV recorder.
 */
class OboeAudioBridge(private val context: Context) {
    private val sampleRate = 48_000
    private val recording = AtomicBoolean(false)
    private var audioTrack: AudioTrack? = null
    private var audioRecord: AudioRecord? = null
    private var recordThread: Thread? = null
    private var currentVoiceoverFile: File? = null
    private val activePlayers = mutableMapOf<String, MediaPlayer>()
    private val playerPaths = mutableMapOf<String, String>()
    private val audioManager = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var focusRequest: AudioFocusRequest? = null
    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        if (change == AudioManager.AUDIOFOCUS_LOSS ||
            change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT
        ) {
            pauseAllAudio()
        }
    }

    private fun requestAudioFocus() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            if (focusRequest == null) {
                focusRequest = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                    .setAudioAttributes(
                        AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                            .build()
                    )
                    .setOnAudioFocusChangeListener(focusListener)
                    .build()
            }
            focusRequest?.let { audioManager.requestAudioFocus(it) }
        } else {
            @Suppress("DEPRECATION")
            audioManager.requestAudioFocus(
                focusListener,
                AudioManager.STREAM_MUSIC,
                AudioManager.AUDIOFOCUS_GAIN,
            )
        }
    }

    private fun abandonAudioFocus() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
        } else {
            @Suppress("DEPRECATION")
            audioManager.abandonAudioFocus(focusListener)
        }
    }

    fun syncAudioTracks(tracks: List<Map<String, Any>>, playing: Boolean) {
        if (playing && tracks.isNotEmpty()) {
            requestAudioFocus()
        }
        val activeIds = mutableSetOf<String>()
        for (entry in tracks) {
            val id = entry["id"] as? String ?: continue
            val rawPath = entry["path"] as? String ?: continue
            if (rawPath.isBlank()) continue
            val resolvedPath = resolveToCachePath(rawPath)
            val positionMs = ((entry["position_ms"] as? Number)?.toInt() ?: 0).coerceAtLeast(0)
            val volume = ((entry["volume"] as? Number)?.toFloat() ?: 1.0f).coerceIn(0f, 1f)
            val muted = entry["muted"] as? Boolean ?: false
            val speed = ((entry["speed"] as? Number)?.toFloat() ?: 1.0f).coerceIn(0.1f, 8.0f)
            val targetVol = if (muted) 0f else volume

            activeIds.add(id)
            var player = activePlayers[id]
            if (player == null || playerPaths[id] != resolvedPath) {
                releaseSinglePlayer(id)
                player = try {
                    MediaPlayer().apply {
                        setAudioAttributes(
                            AudioAttributes.Builder()
                                .setUsage(AudioAttributes.USAGE_MEDIA)
                                .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                                .build()
                        )
                        setDataSource(resolvedPath)
                        prepare()
                        setVolume(targetVol, targetVol)
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                            playbackParams = PlaybackParams().setSpeed(speed)
                        }
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                            seekTo(positionMs.toLong(), MediaPlayer.SEEK_CLOSEST)
                        } else {
                            seekTo(positionMs)
                        }
                    }
                } catch (e: Exception) {
                    Log.e("KadrAudio", "Failed to prepare audio track $id ($resolvedPath): ${e.message}", e)
                    null
                }
                if (player != null) {
                    activePlayers[id] = player
                    playerPaths[id] = resolvedPath
                }
            }

            if (player != null) {
                runCatching {
                    player.setVolume(targetVol, targetVol)
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        val wasPlaying = player.isPlaying
                        val params = player.playbackParams
                        if (kotlin.math.abs(params.speed - speed) > 0.02f) {
                            player.playbackParams = params.setSpeed(speed)
                            if (!wasPlaying && player.isPlaying) {
                                player.pause()
                            }
                        }
                    }
                    if (kotlin.math.abs(player.currentPosition - positionMs) > 200) {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                            player.seekTo(positionMs.toLong(), MediaPlayer.SEEK_CLOSEST)
                        } else {
                            player.seekTo(positionMs)
                        }
                    }
                    if (playing && !player.isPlaying) {
                        player.start()
                    } else if (!playing && player.isPlaying) {
                        player.pause()
                    }
                }.onFailure { e ->
                    Log.e("KadrAudio", "Failed to sync audio track $id: ${e.message}", e)
                }
            }
        }

        val staleIds = activePlayers.keys.filter { it !in activeIds }
        for (staleId in staleIds) {
            releaseSinglePlayer(staleId)
        }
    }

    fun pauseAllAudio() {
        for ((id, player) in activePlayers) {
            runCatching {
                if (player.isPlaying) player.pause()
            }.onFailure { e ->
                Log.e("KadrAudio", "Failed to pause audio track $id: ${e.message}", e)
            }
        }
    }

    private fun releaseSinglePlayer(id: String) {
        val player = activePlayers.remove(id)
        playerPaths.remove(id)
        if (player != null) {
            runCatching { player.stop() }
            runCatching { player.release() }
        }
    }

    private fun releaseAllAudio() {
        val ids = activePlayers.keys.toList()
        for (id in ids) {
            releaseSinglePlayer(id)
        }
        abandonAudioFocus()
    }

    private fun resolveToCachePath(uriString: String): String {
        if (!uriString.startsWith("content://")) {
            return uriString.removePrefix("file://")
        }
        val cacheDir = File(context.cacheDir, "kadr_media").apply { mkdirs() }
        val hash = MessageDigest.getInstance("SHA-256")
            .digest(uriString.toByteArray())
            .joinToString("") { "%02x".format(it) }
            .take(16)
        val existing = cacheDir.listFiles()?.firstOrNull { it.name.startsWith(hash) && it.length() > 0L }
        if (existing != null) return existing.absolutePath
        val target = File(cacheDir, "$hash.m4a")
        return try {
            val input = context.contentResolver.openInputStream(Uri.parse(uriString))
                ?: return uriString
            input.use { src ->
                FileOutputStream(target).use { dst ->
                    src.copyTo(dst)
                }
            }
            target.absolutePath
        } catch (e: Exception) {
            Log.e("KadrAudio", "[AUDIO] Failed to copy audio URI $uriString: ${e.message}", e)
            runCatching { if (target.exists()) target.delete() }
            uriString
        }
    }

    fun openOutputStream(): AudioTrack {
        releaseOutputStream()
        val channelMask = AudioFormat.CHANNEL_OUT_STEREO
        val encoding = AudioFormat.ENCODING_PCM_FLOAT
        val minBuf = AudioTrack.getMinBufferSize(sampleRate, channelMask, encoding)
        val track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                    .build()
            )
            .setAudioFormat(
                AudioFormat.Builder()
                    .setEncoding(encoding)
                    .setSampleRate(sampleRate)
                    .setChannelMask(channelMask)
                    .build()
            )
            .setBufferSizeInBytes(maxOf(minBuf, 4096))
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .build()
        track.play()
        audioTrack = track
        return track
    }

    fun writeStereoFloat(samples: FloatArray): Int {
        val track = audioTrack ?: openOutputStream()
        return track.write(samples, 0, samples.size, AudioTrack.WRITE_NON_BLOCKING)
    }

    @SuppressLint("MissingPermission")
    fun startVoiceoverRecording(): Boolean {
        if (recording.get()) return true
        val minBuf = AudioRecord.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) return false

        val outFile = File(context.filesDir, "voiceover_${System.currentTimeMillis()}.wav")
        currentVoiceoverFile = outFile

        val recorder = try {
            AudioRecord(
                MediaRecorder.AudioSource.MIC,
                sampleRate,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                maxOf(minBuf * 2, 4096),
            )
        } catch (e: Exception) {
            Log.e("KadrAudio", "[AUDIO] AudioRecord init failed: ${e.message}", e)
            return false
        }
        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            return false
        }

        audioRecord = recorder
        recording.set(true)
        try {
            recorder.startRecording()
        } catch (e: Exception) {
            Log.e("KadrAudio", "[AUDIO] startRecording failed: ${e.message}", e)
            recording.set(false)
            runCatching { recorder.release() }
            audioRecord = null
            return false
        }

        recordThread = Thread {
            val buffer = ByteArray(4096)
            var totalBytes = 0L
            try {
                FileOutputStream(outFile).use { fos ->
                    fos.write(ByteArray(44)) // Placeholder RIFF header
                    while (recording.get()) {
                        val read = recorder.read(buffer, 0, buffer.size)
                        if (read > 0) {
                            fos.write(buffer, 0, read)
                            totalBytes += read
                        } else if (read < 0) {
                            Log.w("KadrAudio", "[AUDIO] AudioRecord.read returned error $read")
                            break
                        }
                    }
                }
                writeWavHeader(outFile, totalBytes, sampleRate, 1, 16)
            } catch (e: Exception) {
                Log.e("KadrAudio", "[AUDIO] Voiceover recording I/O error: ${e.message}", e)
                recording.set(false)
            }
        }.apply { start() }
        return true
    }

    fun stopVoiceoverRecording(): String? {
        if (!recording.getAndSet(false)) return null
        runCatching { audioRecord?.stop() }
        recordThread?.join(1500)
        recordThread = null
        audioRecord?.release()
        audioRecord = null
        return currentVoiceoverFile?.absolutePath
    }

    private fun writeWavHeader(
        file: File,
        dataSize: Long,
        sampleRate: Int,
        channels: Int,
        bitsPerSample: Int,
    ) {
        val byteRate = sampleRate * channels * bitsPerSample / 8
        val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("RIFF".toByteArray())
            putInt((36 + dataSize).toInt())
            put("WAVE".toByteArray())
            put("fmt ".toByteArray())
            putInt(16)
            putShort(1.toShort()) // PCM
            putShort(channels.toShort())
            putInt(sampleRate)
            putInt(byteRate)
            putShort((channels * bitsPerSample / 8).toShort())
            putShort(bitsPerSample.toShort())
            put("data".toByteArray())
            putInt(dataSize.toInt())
        }.array()
        RandomAccessFile(file, "rw").use { raf ->
            raf.seek(0)
            raf.write(header)
        }
    }

    private fun releaseOutputStream() {
        runCatching { audioTrack?.stop() }
        runCatching { audioTrack?.release() }
        audioTrack = null
    }

    fun release() {
        stopVoiceoverRecording()
        releaseAllAudio()
        releaseOutputStream()
    }
}

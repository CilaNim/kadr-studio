package com.kadr.studio

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Low-latency 48 kHz stereo float audio bridge and voiceover WAV recorder.
 * Provides direct playback buffer configuration compatible with Oboe JNI streams.
 */
class OboeAudioBridge(private val context: Context) {
    private val sampleRate = 48_000
    private val recording = AtomicBoolean(false)
    private var audioTrack: AudioTrack? = null
    private var audioRecord: AudioRecord? = null
    private var recordThread: Thread? = null
    private var currentVoiceoverFile: File? = null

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

        val recorder = AudioRecord(
            MediaRecorder.AudioSource.MIC,
            sampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
            maxOf(minBuf * 2, 4096),
        )
        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            return false
        }

        audioRecord = recorder
        recording.set(true)
        recorder.startRecording()

        recordThread = Thread {
            val buffer = ByteArray(4096)
            var totalBytes = 0L
            FileOutputStream(outFile).use { fos ->
                fos.write(ByteArray(44)) // Placeholder RIFF header
                while (recording.get()) {
                    val read = recorder.read(buffer, 0, buffer.size)
                    if (read > 0) {
                        fos.write(buffer, 0, read)
                        totalBytes += read
                    }
                }
            }
            writeWavHeader(outFile, totalBytes, sampleRate, 1, 16)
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
        releaseOutputStream()
    }
}

package com.kadr.studio

import java.io.File
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

/**
 * Main FlutterActivity wiring hardware codec, low-latency audio, and memory trim bridges.
 */
class MainActivity : FlutterActivity() {
    private lateinit var engineChannel: MethodChannel
    private lateinit var mediaCodecBridge: MediaCodecBridge
    private lateinit var audioBridge: OboeAudioBridge
    private lateinit var memoryTrimListener: MemoryTrimListener

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val messenger = flutterEngine.dartExecutor.binaryMessenger

        engineChannel = MethodChannel(messenger, "kadr/engine")
        val storageChannel = MethodChannel(messenger, "kadr/storage")
        mediaCodecBridge = MediaCodecBridge(this, flutterEngine.renderer)
        audioBridge = OboeAudioBridge(this)
        memoryTrimListener = MemoryTrimListener { level ->
            runOnUiThread {
                engineChannel.invokeMethod("onSaveNow", null)
                engineChannel.invokeMethod("onTrimMemory", level)
            }
        }
        application.registerComponentCallbacks(memoryTrimListener)

        storageChannel.setMethodCallHandler { call, result ->
            val target = File(filesDir, "kadr_autosave.json")
            val tmp = File(filesDir, "kadr_autosave.json.tmp")
            when (call.method) {
                "saveState" -> {
                    val json = call.argument<String>("json")
                    if (json == null) {
                        result.error("INVALID_STATE", "Missing json payload", null)
                    } else {
                        runCatching {
                            tmp.writeText(json, Charsets.UTF_8)
                            if (!tmp.renameTo(target)) {
                                target.writeText(json, Charsets.UTF_8)
                                tmp.delete()
                            }
                        }.onSuccess {
                            result.success(true)
                        }.onFailure { e ->
                            result.error("SAVE_FAILED", e.message, null)
                        }
                    }
                }
                "loadState" -> {
                    val content = if (target.exists()) runCatching { target.readText(Charsets.UTF_8) }.getOrNull() else null
                    result.success(content)
                }
                else -> result.notImplemented()
            }
        }

        engineChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "dispatch" -> {
                    // Forwarded to native kadr_ffi library when linked into jniLibs.
                    result.success("{}")
                }
                else -> result.notImplemented()
            }
        }

        MethodChannel(messenger, "kadr/media_codec").setMethodCallHandler { call, result ->
            when (call.method) {
                "registerTexture" -> {
                    val texId = mediaCodecBridge.createPreviewSurfaceTexture()
                    result.success(texId)
                }
                "probeHardwareCodecs" -> {
                    result.success(mediaCodecBridge.supportedHardwareCodecs())
                }
                "releaseTexture" -> {
                    mediaCodecBridge.releasePreviewSurfaceTexture()
                    result.success(null)
                }
                "importAndProbe" -> {
                    val uri = call.argument<String>("uri")
                    if (uri.isNullOrBlank()) {
                        result.error("INVALID_URI", "URI is empty", null)
                    } else {
                        Thread {
                            val probed = mediaCodecBridge.importAndProbeMedia(uri)
                            runOnUiThread { result.success(probed) }
                        }.start()
                    }
                }
                "loadVideo" -> {
                    val path = call.argument<String>("path") ?: ""
                    val posMs = call.argument<Number>("position_ms")?.toInt() ?: 0
                    val speed = call.argument<Number>("speed")?.toFloat() ?: 1.0f
                    val volume = call.argument<Number>("volume")?.toFloat() ?: 1.0f
                    val muted = call.argument<Boolean>("muted") ?: false
                    val playing = call.argument<Boolean>("playing") ?: false
                    val ok = mediaCodecBridge.loadVideo(path, posMs, speed, volume, muted, playing)
                    result.success(ok)
                }
                "seekVideo" -> {
                    val posMs = call.argument<Number>("position_ms")?.toInt() ?: 0
                    mediaCodecBridge.seekVideo(posMs)
                    result.success(null)
                }
                "playVideo" -> {
                    val posMs = call.argument<Number>("position_ms")?.toInt() ?: 0
                    val speed = call.argument<Number>("speed")?.toFloat() ?: 1.0f
                    val volume = call.argument<Number>("volume")?.toFloat() ?: 1.0f
                    val muted = call.argument<Boolean>("muted") ?: false
                    mediaCodecBridge.playVideo(posMs, speed, volume, muted)
                    result.success(null)
                }
                "pauseVideo" -> {
                    mediaCodecBridge.pauseVideo()
                    result.success(null)
                }
                "setVideoParams" -> {
                    val speed = call.argument<Number>("speed")?.toFloat() ?: 1.0f
                    val volume = call.argument<Number>("volume")?.toFloat() ?: 1.0f
                    val muted = call.argument<Boolean>("muted") ?: false
                    mediaCodecBridge.setVideoParams(speed, volume, muted)
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }

        MethodChannel(messenger, "kadr/audio").setMethodCallHandler { call, result ->
            when (call.method) {
                "startVoiceover" -> {
                    val ok = audioBridge.startVoiceoverRecording()
                    result.success(ok)
                }
                "stopVoiceover" -> {
                    val path = audioBridge.stopVoiceoverRecording()
                    result.success(path)
                }
                "syncAudioTracks" -> {
                    @Suppress("UNCHECKED_CAST")
                    val tracks = call.argument<List<Map<String, Any>>>("tracks") ?: emptyList()
                    val playing = call.argument<Boolean>("playing") ?: false
                    audioBridge.syncAudioTracks(tracks, playing)
                    result.success(null)
                }
                "pauseAllAudio" -> {
                    audioBridge.pauseAllAudio()
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }
    }

    override fun onStop() {
        if (::engineChannel.isInitialized) {
            engineChannel.invokeMethod("onSaveNow", null)
        }
        super.onStop()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (::memoryTrimListener.isInitialized) {
            memoryTrimListener.onTrimMemory(level)
        }
    }

    override fun onDestroy() {
        if (::memoryTrimListener.isInitialized) {
            application.unregisterComponentCallbacks(memoryTrimListener)
        }
        if (::mediaCodecBridge.isInitialized) {
            mediaCodecBridge.releaseAll()
        }
        if (::audioBridge.isInitialized) {
            audioBridge.release()
        }
        super.onDestroy()
    }
}

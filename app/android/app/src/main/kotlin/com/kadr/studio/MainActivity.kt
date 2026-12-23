package com.kadr.studio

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
        mediaCodecBridge = MediaCodecBridge(flutterEngine.renderer)
        audioBridge = OboeAudioBridge(this)
        memoryTrimListener = MemoryTrimListener { level ->
            runOnUiThread {
                engineChannel.invokeMethod("onTrimMemory", level)
            }
        }
        application.registerComponentCallbacks(memoryTrimListener)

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
                else -> result.notImplemented()
            }
        }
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

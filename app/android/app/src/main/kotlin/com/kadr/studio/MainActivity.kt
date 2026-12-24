package com.kadr.studio

import android.content.Intent
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File

/**
 * Main FlutterActivity wiring hardware codec, low-latency audio, persistent storage/SAF picker,
 * and memory trim bridges.
 */
class MainActivity : FlutterActivity() {
    private lateinit var engineChannel: MethodChannel
    private lateinit var mediaCodecBridge: MediaCodecBridge
    private lateinit var audioBridge: OboeAudioBridge
    private lateinit var storagePickerBridge: StoragePickerBridge
    private lateinit var memoryTrimListener: MemoryTrimListener

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val messenger = flutterEngine.dartExecutor.binaryMessenger

        engineChannel = MethodChannel(messenger, "kadr/engine")
        val storageChannel = MethodChannel(messenger, "kadr/storage")
        mediaCodecBridge = MediaCodecBridge(this, flutterEngine.renderer)
        audioBridge = OboeAudioBridge(this)
        storagePickerBridge = StoragePickerBridge(this)
        memoryTrimListener = MemoryTrimListener { level ->
            runOnUiThread {
                engineChannel.invokeMethod("onSaveNow", null)
                engineChannel.invokeMethod("onTrimMemory", level)
            }
        }
        application.registerComponentCallbacks(memoryTrimListener)

        storageChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "saveState" -> {
                    val json = call.argument<String>("json")
                    if (json == null) {
                        result.error("INVALID_STATE", "Missing json payload", null)
                    } else {
                        val ok = storagePickerBridge.saveStateAtomic(json)
                        if (ok) {
                            result.success(true)
                        } else {
                            result.error("SAVE_FAILED", "Atomic save failed", null)
                        }
                    }
                }
                "loadState" -> {
                    result.success(storagePickerBridge.loadStateWithBackup())
                }
                "savePreferences" -> {
                    val json = call.argument<String>("json") ?: "{}"
                    result.success(storagePickerBridge.savePreferences(json))
                }
                "loadPreferences" -> {
                    result.success(storagePickerBridge.loadPreferences())
                }
                "pickProjectFolder" -> {
                    storagePickerBridge.pickProjectFolder(result)
                }
                "exportProjectToTree" -> {
                    val uri = call.argument<String>("uri") ?: ""
                    val projectName = call.argument<String>("project_name") ?: "kadr_project"
                    val manifest = call.argument<String>("manifest_json") ?: "{}"
                    @Suppress("UNCHECKED_CAST")
                    val mediaPaths = call.argument<List<String>>("media_paths") ?: emptyList()
                    Thread {
                        val outcome = storagePickerBridge.exportProjectToTree(uri, projectName, manifest, mediaPaths)
                        runOnUiThread { result.success(outcome) }
                    }.start()
                }
                "saveExportToGallery" -> {
                    val localPath = call.argument<String>("local_path") ?: ""
                    val displayName = call.argument<String>("display_name") ?: "kadr_export.mp4"
                    Thread {
                        val outcome = storagePickerBridge.saveExportToGallery(localPath, displayName)
                        runOnUiThread { result.success(outcome) }
                    }.start()
                }
                "saveExportToFiles" -> {
                    val localPath = call.argument<String>("local_path") ?: ""
                    val suggestedName = call.argument<String>("suggested_name") ?: "kadr_export.mp4"
                    val mimeType = call.argument<String>("mime_type") ?: "video/mp4"
                    storagePickerBridge.saveExportToFiles(localPath, suggestedName, mimeType, result)
                }
                "fileExists" -> {
                    val path = call.argument<String>("path") ?: ""
                    val cleaned = path.removePrefix("file://")
                    result.success(cleaned.isNotEmpty() && File(cleaned).exists())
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
                    val projectId = call.argument<String>("project_id") ?: "default"
                    if (uri.isNullOrBlank()) {
                        result.error("INVALID_URI", "URI is empty", null)
                    } else {
                        Thread {
                            val probed = mediaCodecBridge.importAndProbeMedia(uri, projectId)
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
                "exportTimeline" -> {
                    @Suppress("UNCHECKED_CAST")
                    val clips = call.argument<List<Map<String, Any>>>("clips") ?: emptyList()
                    val outputName = call.argument<String>("output_name") ?: "kadr_export.mp4"
                    Thread {
                        val res = mediaCodecBridge.exportTimeline(clips, outputName)
                        runOnUiThread { result.success(res) }
                    }.start()
                }
                "cancelExport" -> {
                    val path = call.argument<String>("path")
                    mediaCodecBridge.cancelAndCleanup(path)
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

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (::storagePickerBridge.isInitialized &&
            storagePickerBridge.onActivityResult(requestCode, resultCode, data)
        ) {
            return
        }
        super.onActivityResult(requestCode, resultCode, data)
    }

    override fun onPause() {
        if (::engineChannel.isInitialized) {
            engineChannel.invokeMethod("onSaveNow", null)
        }
        if (::mediaCodecBridge.isInitialized) {
            mediaCodecBridge.pauseVideo()
        }
        if (::audioBridge.isInitialized) {
            audioBridge.pauseAllAudio()
        }
        super.onPause()
    }

    override fun onResume() {
        super.onResume()
        if (::engineChannel.isInitialized) {
            engineChannel.invokeMethod("onRefreshPreview", null)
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

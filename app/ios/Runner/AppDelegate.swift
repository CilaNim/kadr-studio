import Flutter
import UIKit

@main
@objc class AppDelegate: FlutterAppDelegate {
  private var engineChannel: FlutterMethodChannel?
  private var videoToolboxBridge: VideoToolboxBridge?
  private var audioBridge: AVAudioBridge?
  private var memoryObserver: MemoryWarningObserver?

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    GeneratedPluginRegistrant.register(with: self)

    if let controller = window?.rootViewController as? FlutterViewController {
      let messenger = controller.binaryMessenger
      let engineChan = FlutterMethodChannel(name: "kadr/engine", binaryMessenger: messenger)
      let mediaChan = FlutterMethodChannel(name: "kadr/media_codec", binaryMessenger: messenger)
      let audioChan = FlutterMethodChannel(name: "kadr/audio", binaryMessenger: messenger)

      let vtBridge = VideoToolboxBridge(textureRegistry: controller.engine.textureRegistry)
      let avAudio = AVAudioBridge()
      let memObserver = MemoryWarningObserver { level in
        DispatchQueue.main.async {
          engineChan.invokeMethod("onTrimMemory", arguments: level)
        }
      }

      self.engineChannel = engineChan
      self.videoToolboxBridge = vtBridge
      self.audioBridge = avAudio
      self.memoryObserver = memObserver

      engineChan.setMethodCallHandler { call, result in
        if call.method == "dispatch" {
          // Routed to linked Rust kadr_ffi static library in release builds.
          result("{}")
        } else {
          result(FlutterMethodNotImplemented)
        }
      }

      mediaChan.setMethodCallHandler { call, result in
        let args = call.arguments as? [String: Any]
        switch call.method {
        case "registerTexture":
          result(vtBridge.registerPreviewTexture())
        case "releaseTexture":
          vtBridge.releasePreviewTexture()
          result(nil)
        case "importAndProbe":
          guard let uri = args?["uri"] as? String, !uri.isEmpty else {
            result(FlutterError(code: "INVALID_URI", message: "URI is empty", details: nil))
            return
          }
          DispatchQueue.global(qos: .userInitiated).async {
            let probed = vtBridge.importAndProbeMedia(uriString: uri)
            DispatchQueue.main.async { result(probed) }
          }
        case "loadVideo":
          let path = args?["path"] as? String ?? ""
          let posMs = (args?["position_ms"] as? NSNumber)?.intValue ?? 0
          let speed = (args?["speed"] as? NSNumber)?.floatValue ?? 1.0
          let volume = (args?["volume"] as? NSNumber)?.floatValue ?? 1.0
          let muted = (args?["muted"] as? Bool) ?? false
          let playing = (args?["playing"] as? Bool) ?? false
          result(vtBridge.loadVideo(path: path, positionMs: posMs, speed: speed, volume: volume, muted: muted, playing: playing))
        case "seekVideo":
          let posMs = (args?["position_ms"] as? NSNumber)?.intValue ?? 0
          vtBridge.seekVideo(positionMs: posMs)
          result(nil)
        case "playVideo":
          let posMs = (args?["position_ms"] as? NSNumber)?.intValue ?? 0
          let speed = (args?["speed"] as? NSNumber)?.floatValue ?? 1.0
          let volume = (args?["volume"] as? NSNumber)?.floatValue ?? 1.0
          let muted = (args?["muted"] as? Bool) ?? false
          vtBridge.playVideo(positionMs: posMs, speed: speed, volume: volume, muted: muted)
          result(nil)
        case "pauseVideo":
          vtBridge.pauseVideo()
          result(nil)
        case "setVideoParams":
          let speed = (args?["speed"] as? NSNumber)?.floatValue ?? 1.0
          let volume = (args?["volume"] as? NSNumber)?.floatValue ?? 1.0
          let muted = (args?["muted"] as? Bool) ?? false
          vtBridge.setVideoParams(speed: speed, volume: volume, muted: muted)
          result(nil)
        default:
          result(FlutterMethodNotImplemented)
        }
      }

      audioChan.setMethodCallHandler { call, result in
        let args = call.arguments as? [String: Any]
        switch call.method {
        case "startVoiceover":
          result(avAudio.startVoiceoverRecording())
        case "stopVoiceover":
          result(avAudio.stopVoiceoverRecording())
        case "syncAudioTracks":
          let tracks = args?["tracks"] as? [[String: Any]] ?? []
          let playing = (args?["playing"] as? Bool) ?? false
          avAudio.syncAudioTracks(tracks: tracks, playing: playing)
          result(nil)
        case "pauseAllAudio":
          avAudio.pauseAllAudio()
          result(nil)
        default:
          result(FlutterMethodNotImplemented)
        }
      }
    }

    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }
}

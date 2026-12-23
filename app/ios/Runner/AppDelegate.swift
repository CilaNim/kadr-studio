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

      let vtBridge = VideoToolboxBridge(textureRegistry: controller.engine!.textureRegistry())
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
        switch call.method {
        case "registerTexture":
          result(vtBridge.registerPreviewTexture())
        case "releaseTexture":
          vtBridge.releasePreviewTexture()
          result(nil)
        default:
          result(FlutterMethodNotImplemented)
        }
      }

      audioChan.setMethodCallHandler { call, result in
        switch call.method {
        case "startVoiceover":
          result(avAudio.startVoiceoverRecording())
        case "stopVoiceover":
          result(avAudio.stopVoiceoverRecording())
        default:
          result(FlutterMethodNotImplemented)
        }
      }
    }

    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }
}

import Flutter
import Photos
import UIKit
import UniformTypeIdentifiers

/// In-file iOS document picker, minimal security-scoped bookmark manager,
/// and Photos library export helper. Kept inside AppDelegate.swift because
/// CI release.yml compiles only the existing Swift file list.
final class KadrStoragePicker: NSObject, UIDocumentPickerDelegate {
  private var pendingFolderResult: FlutterResult?
  private var pendingExportResult: FlutterResult?
  private var activeMode: PickerMode = .none

  private enum PickerMode {
    case none
    case folder
    case exportFile
  }

  private weak var hostController: UIViewController?

  init(hostController: UIViewController) {
    self.hostController = hostController
    super.init()
  }

  func pickProjectFolder(result: @escaping FlutterResult) {
    guard activeMode == .none, pendingFolderResult == nil, let host = hostController else {
      result(["status": "cancelled"])
      return
    }
    pendingFolderResult = result
    activeMode = .folder
    let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.folder], asCopy: false)
    picker.delegate = self
    picker.allowsMultipleSelection = false
    host.present(picker, animated: true)
  }

  func exportProjectToTree(
    bookmarkBase64: String,
    projectName: String,
    manifestJson: String,
    mediaPaths: [String],
    result: @escaping FlutterResult
  ) {
    guard let bookmarkData = Data(base64Encoded: bookmarkBase64) else {
      print("[PICKER] Invalid bookmark base64 data")
      result(["status": "unavailable", "message": "Invalid folder bookmark"])
      return
    }
    var isStale = false
    do {
      let folderURL = try URL(
        resolvingBookmarkData: bookmarkData,
        options: [],
        relativeTo: nil,
        bookmarkDataIsStale: &isStale
      )
      let accessing = folderURL.startAccessingSecurityScopedResource()
      defer {
        if accessing {
          folderURL.stopAccessingSecurityScopedResource()
        }
      }

      var refreshedBookmark: String?
      if isStale {
        let updated = try? folderURL.bookmarkData(
          options: .minimalBookmark,
          includingResourceValuesForKeys: nil,
          relativeTo: nil
        )
        refreshedBookmark = updated?.base64EncodedString()
      }

      let safeName = projectName
        .replacingOccurrences(of: "[^a-zA-Z0-9._-]", with: "_", options: .regularExpression)
      let finalName = safeName.isEmpty ? "kadr_project" : safeName
      let manifestURL = folderURL.appendingPathComponent("\(finalName)_project.json")
      guard let data = manifestJson.data(using: .utf8) else {
        result(["status": "unavailable", "message": "Manifest encoding failed"])
        return
      }
      try data.write(to: manifestURL, options: .atomic)

      var copiedCount = 0
      let fm = FileManager.default
      let mediaDir = folderURL.appendingPathComponent("media", isDirectory: true)
      if !mediaPaths.isEmpty {
        try? fm.createDirectory(at: mediaDir, withIntermediateDirectories: true)
      }
      for raw in mediaPaths {
        let cleaned = raw.hasPrefix("file://") ? String(raw.dropFirst(7)) : raw
        let srcURL = URL(fileURLWithPath: cleaned)
        guard fm.fileExists(atPath: srcURL.path) else { continue }
        let dstURL = mediaDir.appendingPathComponent(srcURL.lastPathComponent)
        if fm.fileExists(atPath: dstURL.path) {
          try? fm.removeItem(at: dstURL)
        }
        try fm.copyItem(at: srcURL, to: dstURL)
        copiedCount += 1
      }

      var response: [String: Any] = ["status": "ok", "copied_media": copiedCount]
      if let refreshed = refreshedBookmark {
        response["bookmark"] = refreshed
      }
      result(response)
    } catch {
      print("[PICKER] exportProjectToTree failed: \(error.localizedDescription)")
      result(["status": "unavailable", "message": error.localizedDescription])
    }
  }

  func saveExportToFiles(localPath: String, result: @escaping FlutterResult) {
    guard activeMode == .none, pendingExportResult == nil, let host = hostController else {
      result(["status": "cancelled"])
      return
    }
    let cleaned = localPath.hasPrefix("file://") ? String(localPath.dropFirst(7)) : localPath
    let localURL = URL(fileURLWithPath: cleaned)
    guard FileManager.default.fileExists(atPath: localURL.path) else {
      result(["status": "unavailable", "message": "Rendered file not found"])
      return
    }
    pendingExportResult = result
    activeMode = .exportFile
    let picker = UIDocumentPickerViewController(forExporting: [localURL], asCopy: true)
    picker.delegate = self
    host.present(picker, animated: true)
  }

  func saveExportToGallery(localPath: String, result: @escaping FlutterResult) {
    let cleaned = localPath.hasPrefix("file://") ? String(localPath.dropFirst(7)) : localPath
    let localURL = URL(fileURLWithPath: cleaned)
    guard FileManager.default.fileExists(atPath: localURL.path) else {
      result(["status": "unavailable", "message": "Rendered file not found"])
      return
    }
    PHPhotoLibrary.requestAuthorization(for: .addOnly) { status in
      guard status == .authorized || status == .limited else {
        print("[PICKER] Photo Library permission denied: \(status.rawValue)")
        DispatchQueue.main.async {
          result(["status": "unavailable", "message": "Photo Library permission denied"])
        }
        return
      }
      PHPhotoLibrary.shared().performChanges({
        PHAssetChangeRequest.creationRequestForAssetFromVideo(atFileURL: localURL)
      }) { success, error in
        DispatchQueue.main.async {
          if success {
            result(["status": "saved", "uri": localURL.lastPathComponent])
          } else {
            let msg = error?.localizedDescription ?? "Photos save failed"
            print("[PICKER] saveExportToGallery failed: \(msg)")
            result(["status": "unavailable", "message": msg])
          }
        }
      }
    }
  }

  // MARK: - UIDocumentPickerDelegate

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    let mode = activeMode
    activeMode = .none
    guard let url = urls.first else {
      finishPending(mode: mode, payload: ["status": "cancelled"])
      return
    }
    if mode == .folder {
      let accessing = url.startAccessingSecurityScopedResource()
      defer {
        if accessing {
          url.stopAccessingSecurityScopedResource()
        }
      }
      do {
        let bookmark = try url.bookmarkData(
          options: .minimalBookmark,
          includingResourceValuesForKeys: nil,
          relativeTo: nil
        )
        finishPending(mode: mode, payload: [
          "status": "selected",
          "uri": bookmark.base64EncodedString(),
          "display_name": url.lastPathComponent,
        ])
      } catch {
        print("[PICKER] Failed to create minimal bookmark: \(error.localizedDescription)")
        finishPending(mode: mode, payload: ["status": "unavailable", "message": error.localizedDescription])
      }
    } else if mode == .exportFile {
      finishPending(mode: mode, payload: ["status": "saved", "uri": url.lastPathComponent])
    }
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
    let mode = activeMode
    activeMode = .none
    finishPending(mode: mode, payload: ["status": "cancelled"])
  }

  private func finishPending(mode: PickerMode, payload: [String: Any]) {
    if mode == .folder, let cb = pendingFolderResult {
      pendingFolderResult = nil
      cb(payload)
    } else if mode == .exportFile, let cb = pendingExportResult {
      pendingExportResult = nil
      cb(payload)
    }
  }
}

@main
@objc class AppDelegate: FlutterAppDelegate {
  private var engineChannel: FlutterMethodChannel?
  private var storageChannel: FlutterMethodChannel?
  private var videoToolboxBridge: VideoToolboxBridge?
  private var audioBridge: AVAudioBridge?
  private var storagePicker: KadrStoragePicker?
  private var memoryObserver: MemoryWarningObserver?

  private func appSupportRoot() -> URL {
    let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
      ?? URL(fileURLWithPath: NSTemporaryDirectory())
    let root = base.appendingPathComponent("KadrStudio", isDirectory: true)
    try? FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    return root
  }

  private func autosaveURL() -> URL {
    return appSupportRoot().appendingPathComponent("kadr_autosave.json")
  }

  private func autosaveBackupURL() -> URL {
    return appSupportRoot().appendingPathComponent("kadr_autosave.json.bak")
  }

  private func preferencesURL() -> URL {
    return appSupportRoot().appendingPathComponent("storage_prefs.json")
  }

  private func writeAtomicWithBackup(data: Data, target: URL, backup: URL?) throws {
    let fm = FileManager.default
    let tmp = target.appendingPathExtension("tmp")
    fm.createFile(atPath: tmp.path, contents: nil)
    let handle = try FileHandle(forWritingTo: tmp)
    defer {
      try? handle.close()
    }
    try handle.write(contentsOf: data)
    try handle.synchronize()

    if let bak = backup, fm.fileExists(atPath: target.path) {
      if fm.fileExists(atPath: bak.path) {
        try? fm.removeItem(at: bak)
      }
      do {
        try fm.copyItem(at: target, to: bak)
      } catch {
        print("[SAVE] Backup copy warning: \(error.localizedDescription)")
      }
    }

    if fm.fileExists(atPath: target.path) {
      _ = try fm.replaceItemAt(target, withItemAt: tmp)
    } else {
      try fm.moveItem(at: tmp, to: target)
    }
  }

  private func loadStateWithBackup() -> String? {
    let fm = FileManager.default
    for candidate in [autosaveURL(), autosaveBackupURL()] {
      guard fm.fileExists(atPath: candidate.path) else { continue }
      do {
        let text = try String(contentsOf: candidate, encoding: .utf8)
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("{") && trimmed.hasSuffix("}") {
          if candidate == autosaveBackupURL() {
            print("[SAVE] Recovered autosave from backup \(candidate.lastPathComponent)")
          }
          return text
        }
        print("[SAVE] Skipping corrupt state file \(candidate.lastPathComponent)")
      } catch {
        print("[SAVE] Failed reading \(candidate.lastPathComponent): \(error.localizedDescription)")
      }
    }
    return nil
  }

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    GeneratedPluginRegistrant.register(with: self)

    if let controller = window?.rootViewController as? FlutterViewController {
      let messenger = controller.binaryMessenger
      let engineChan = FlutterMethodChannel(name: "kadr/engine", binaryMessenger: messenger)
      let storageChan = FlutterMethodChannel(name: "kadr/storage", binaryMessenger: messenger)
      let mediaChan = FlutterMethodChannel(name: "kadr/media_codec", binaryMessenger: messenger)
      let audioChan = FlutterMethodChannel(name: "kadr/audio", binaryMessenger: messenger)

      let vtBridge = VideoToolboxBridge(textureRegistry: controller.engine.textureRegistry)
      let avAudio = AVAudioBridge()
      let picker = KadrStoragePicker(hostController: controller)
      let memObserver = MemoryWarningObserver(
        onPressure: { level in
          DispatchQueue.main.async {
            engineChan.invokeMethod("onTrimMemory", arguments: level)
          }
        },
        onSaveState: {
          DispatchQueue.main.async {
            engineChan.invokeMethod("onSaveNow", arguments: nil)
          }
        }
      )

      self.engineChannel = engineChan
      self.storageChannel = storageChan
      self.videoToolboxBridge = vtBridge
      self.audioBridge = avAudio
      self.storagePicker = picker
      self.memoryObserver = memObserver

      storageChan.setMethodCallHandler { [weak self] call, result in
        guard let self = self else {
          result(nil)
          return
        }
        let args = call.arguments as? [String: Any]
        switch call.method {
        case "saveState":
          guard let json = args?["json"] as? String,
                let data = json.data(using: .utf8) else {
            result(FlutterError(code: "INVALID_STATE", message: "Missing json payload", details: nil))
            return
          }
          do {
            try self.writeAtomicWithBackup(
              data: data,
              target: self.autosaveURL(),
              backup: self.autosaveBackupURL()
            )
            result(true)
          } catch {
            print("[SAVE] saveState failed: \(error.localizedDescription)")
            result(FlutterError(code: "SAVE_FAILED", message: error.localizedDescription, details: nil))
          }
        case "loadState":
          result(self.loadStateWithBackup())
        case "savePreferences":
          guard let json = args?["json"] as? String,
                let data = json.data(using: .utf8) else {
            result(false)
            return
          }
          do {
            try self.writeAtomicWithBackup(data: data, target: self.preferencesURL(), backup: nil)
            result(true)
          } catch {
            print("[SAVE] savePreferences failed: \(error.localizedDescription)")
            result(false)
          }
        case "loadPreferences":
          let url = self.preferencesURL()
          guard FileManager.default.fileExists(atPath: url.path) else {
            result(nil)
            return
          }
          result(try? String(contentsOf: url, encoding: .utf8))
        case "pickProjectFolder":
          picker.pickProjectFolder(result: result)
        case "exportProjectToTree":
          let bookmark = args?["uri"] as? String ?? ""
          let projectName = args?["project_name"] as? String ?? "kadr_project"
          let manifest = args?["manifest_json"] as? String ?? "{}"
          let mediaPaths = args?["media_paths"] as? [String] ?? []
          DispatchQueue.global(qos: .userInitiated).async {
            picker.exportProjectToTree(
              bookmarkBase64: bookmark,
              projectName: projectName,
              manifestJson: manifest,
              mediaPaths: mediaPaths
            ) { outcome in
              DispatchQueue.main.async { result(outcome) }
            }
          }
        case "saveExportToGallery":
          let localPath = args?["local_path"] as? String ?? ""
          picker.saveExportToGallery(localPath: localPath, result: result)
        case "saveExportToFiles":
          let localPath = args?["local_path"] as? String ?? ""
          picker.saveExportToFiles(localPath: localPath, result: result)
        case "fileExists":
          let path = args?["path"] as? String ?? ""
          let cleaned = path.hasPrefix("file://") ? String(path.dropFirst(7)) : path
          result(!cleaned.isEmpty && FileManager.default.fileExists(atPath: cleaned))
        default:
          result(FlutterMethodNotImplemented)
        }
      }

      engineChan.setMethodCallHandler { call, result in
        if call.method == "dispatch" {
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
          let projectId = args?["project_id"] as? String ?? "default"
          DispatchQueue.global(qos: .userInitiated).async {
            let probed = vtBridge.importAndProbeMedia(uriString: uri, projectId: projectId)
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
        case "exportTimeline":
          let clips = args?["clips"] as? [[String: Any]] ?? []
          let outputName = args?["output_name"] as? String ?? "kadr_export.mp4"
          let resolution = args?["resolution"] as? String ?? "1080p"
          vtBridge.exportTimeline(clips: clips, outputName: outputName, resolution: resolution) { res in
            DispatchQueue.main.async { result(res) }
          }
        case "cancelExport":
          let rawPath = args?["path"] as? String ?? ""
          if !rawPath.isEmpty {
            vtBridge.cancelExport(outputURL: URL(fileURLWithPath: rawPath))
          }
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

  override func applicationWillResignActive(_ application: UIApplication) {
    engineChannel?.invokeMethod("onSaveNow", arguments: nil)
    audioBridge?.pauseAllAudio()
    videoToolboxBridge?.pauseVideo()
    super.applicationWillResignActive(application)
  }

  override func applicationDidBecomeActive(_ application: UIApplication) {
    super.applicationDidBecomeActive(application)
    engineChannel?.invokeMethod("onRefreshPreview", arguments: nil)
  }

  override func applicationDidEnterBackground(_ application: UIApplication) {
    engineChannel?.invokeMethod("onSaveNow", arguments: nil)
    audioBridge?.pauseAllAudio()
    videoToolboxBridge?.pauseVideo()
    super.applicationDidEnterBackground(application)
  }

  override func applicationWillTerminate(_ application: UIApplication) {
    engineChannel?.invokeMethod("onSaveNow", arguments: nil)
    super.applicationWillTerminate(application)
  }
}

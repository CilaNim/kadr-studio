import AVFoundation
import Foundation

/// Low-latency AVAudioEngine playback & AVAudioRecorder voiceover bridge (48 kHz PCM).
final class AVAudioBridge {
  private let engine = AVAudioEngine()
  private let playerNode = AVAudioPlayerNode()
  private var recorder: AVAudioRecorder?
  private var voiceoverURL: URL?
  private var activePlayers: [String: AVPlayer] = [:]
  private var playerPaths: [String: String] = [:]
  private var interruptionObserver: NSObjectProtocol?

  init() {
    engine.attach(playerNode)
    if let format = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2) {
      engine.connect(playerNode, to: engine.mainMixerNode, format: format)
    } else {
      print("[AUDIO] Failed to create 48 kHz stereo AVAudioFormat")
    }
    interruptionObserver = NotificationCenter.default.addObserver(
      forName: AVAudioSession.interruptionNotification,
      object: nil,
      queue: .main
    ) { [weak self] note in
      guard let self = self,
            let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
            let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
      if type == .began {
        self.pauseAllAudio()
      } else if type == .ended {
        try? AVAudioSession.sharedInstance().setActive(true)
      }
    }
  }

  func configureSession(forRecording: Bool) {
    let session = AVAudioSession.sharedInstance()
    do {
      if forRecording {
        try session.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker, .allowBluetooth])
      } else {
        try session.setCategory(.playback, mode: .moviePlayback)
      }
      try session.setPreferredSampleRate(48_000)
      try session.setPreferredIOBufferDuration(0.005)
      try session.setActive(true)
    } catch {
      print("[AUDIO] AVAudioSession configureSession failed: \(error.localizedDescription)")
    }
  }

  func startPlaybackEngine() -> Bool {
    configureSession(forRecording: false)
    if engine.isRunning { return true }
    do {
      try engine.start()
      playerNode.play()
      return true
    } catch {
      print("[AUDIO] AVAudioEngine start failed: \(error.localizedDescription)")
      return false
    }
  }

  func startVoiceoverRecording() -> Bool {
    configureSession(forRecording: true)
    let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
      ?? URL(fileURLWithPath: NSTemporaryDirectory())
    let url = docs.appendingPathComponent("voiceover_\(Int(Date().timeIntervalSince1970)).wav")
    voiceoverURL = url

    let settings: [String: Any] = [
      AVFormatIDKey: Int(kAudioFormatLinearPCM),
      AVSampleRateKey: 48_000,
      AVNumberOfChannelsKey: 1,
      AVLinearPCMBitDepthKey: 16,
      AVLinearPCMIsFloatKey: false,
      AVLinearPCMIsBigEndianKey: false,
    ]
    do {
      let rec = try AVAudioRecorder(url: url, settings: settings)
      rec.prepareToRecord()
      recorder = rec
      return rec.record()
    } catch {
      print("[AUDIO] startVoiceoverRecording failed: \(error.localizedDescription)")
      return false
    }
  }

  func stopVoiceoverRecording() -> String? {
    recorder?.stop()
    recorder = nil
    configureSession(forRecording: false)
    return voiceoverURL?.path
  }

  func syncAudioTracks(tracks: [[String: Any]], playing: Bool) {
    configureSession(forRecording: false)
    var activeIds = Set<String>()
    for entry in tracks {
      guard let id = entry["id"] as? String,
            let rawPath = entry["path"] as? String,
            !rawPath.isEmpty else { continue }
      let url = rawPath.hasPrefix("file://")
        ? (URL(string: rawPath) ?? URL(fileURLWithPath: String(rawPath.dropFirst(7))))
        : URL(fileURLWithPath: rawPath)
      let posMs = max(0, (entry["position_ms"] as? NSNumber)?.intValue ?? 0)
      let vol = min(max((entry["volume"] as? NSNumber)?.floatValue ?? 1.0, 0.0), 1.0)
      let muted = (entry["muted"] as? Bool) ?? false
      let speed = min(max((entry["speed"] as? NSNumber)?.floatValue ?? 1.0, 0.1), 8.0)
      let targetVol: Float = muted ? 0.0 : vol

      activeIds.insert(id)
      let player: AVPlayer
      if let existing = activePlayers[id], playerPaths[id] == url.path {
        player = existing
      } else {
        activePlayers[id]?.pause()
        let created = AVPlayer(url: url)
        created.actionAtItemEnd = .pause
        activePlayers[id] = created
        playerPaths[id] = url.path
        player = created
      }

      player.volume = targetVol
      let rawSec = CMTimeGetSeconds(player.currentTime())
      let currentMs = rawSec.isFinite ? Int(rawSec * 1000.0) : posMs
      if abs(currentMs - posMs) > 200 {
        let target = CMTime(seconds: Double(posMs) / 1000.0, preferredTimescale: 1000)
        player.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero)
      }
      if playing {
        player.playImmediately(atRate: speed)
      } else {
        player.pause()
      }
    }

    for staleId in activePlayers.keys where !activeIds.contains(staleId) {
      activePlayers[staleId]?.pause()
      activePlayers.removeValue(forKey: staleId)
      playerPaths.removeValue(forKey: staleId)
    }
  }

  func pauseAllAudio() {
    for player in activePlayers.values {
      player.pause()
    }
  }

  deinit {
    if let obs = interruptionObserver {
      NotificationCenter.default.removeObserver(obs)
    }
    pauseAllAudio()
    recorder?.stop()
    playerNode.stop()
    engine.stop()
  }
}

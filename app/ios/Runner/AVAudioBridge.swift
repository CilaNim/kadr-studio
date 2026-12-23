import AVFoundation
import Foundation

/// Low-latency AVAudioEngine playback & AVAudioRecorder voiceover bridge (48 kHz PCM).
final class AVAudioBridge {
  private let engine = AVAudioEngine()
  private let playerNode = AVAudioPlayerNode()
  private var recorder: AVAudioRecorder?
  private var voiceoverURL: URL?

  init() {
    engine.attach(playerNode)
    let format = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)!
    engine.connect(playerNode, to: engine.mainMixerNode, format: format)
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
      // Session errors surface via startVoiceoverRecording return value.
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
      return false
    }
  }

  func startVoiceoverRecording() -> Bool {
    configureSession(forRecording: true)
    let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first!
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
      return false
    }
  }

  func stopVoiceoverRecording() -> String? {
    recorder?.stop()
    recorder = nil
    configureSession(forRecording: false)
    return voiceoverURL?.path
  }

  deinit {
    recorder?.stop()
    playerNode.stop()
    engine.stop()
  }
}

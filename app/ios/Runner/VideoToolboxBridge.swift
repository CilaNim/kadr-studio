import AVFoundation
import CoreVideo
import Flutter
import Foundation
import VideoToolbox

/// Hardware H.264 / H.265 VideoToolbox decode/encode bridge exposing
/// IOSurface-backed CVPixelBuffers directly to a FlutterTexture for Metal zero-copy preview.
final class VideoToolboxBridge: NSObject, FlutterTexture {
  private weak var textureRegistry: FlutterTextureRegistry?
  private var textureId: Int64?
  private var latestPixelBuffer: CVPixelBuffer?
  private let bufferLock = NSLock()

  private var decompressionSession: VTDecompressionSession?
  private var compressionSession: VTCompressionSession?
  private var assetWriter: AVAssetWriter?
  private var writerInput: AVAssetWriterInput?
  private var pixelBufferAdaptor: AVAssetWriterInputPixelBufferAdaptor?

  private var videoPlayer: AVPlayer?
  private var videoOutput: AVPlayerItemVideoOutput?
  private var displayLink: CADisplayLink?
  private var currentVideoPath: String?
  private var itemStatusObserver: NSKeyValueObservation?
  private var seekInFlight = false
  private var pendingSeekMs: Int?

  init(textureRegistry: FlutterTextureRegistry) {
    self.textureRegistry = textureRegistry
    super.init()
  }

  func registerPreviewTexture() -> Int64? {
    releasePreviewTexture()
    let id = textureRegistry?.register(self)
    textureId = id
    return id
  }

  func releasePreviewTexture() {
    if let id = textureId {
      textureRegistry?.unregisterTexture(id)
      textureId = nil
    }
    bufferLock.lock()
    latestPixelBuffer = nil
    bufferLock.unlock()
    teardownSessions()
  }

  // MARK: - FlutterTexture

  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    bufferLock.lock()
    defer { bufferLock.unlock() }
    guard let pb = latestPixelBuffer else { return nil }
    return Unmanaged.passRetained(pb)
  }

  func updatePreviewBuffer(_ buffer: CVPixelBuffer) {
    bufferLock.lock()
    latestPixelBuffer = buffer
    bufferLock.unlock()
    if let id = textureId {
      textureRegistry?.textureFrameAvailable(id)
    }
  }

  // MARK: - Media Import & AVPlayer Preview Playback

  func importAndProbeMedia(uriString: String, projectId: String = "default") -> [String: Any] {
    let (localURL, relativePath) = resolveToPersistentURL(uriString: uriString, projectId: projectId)
    let asset = AVURLAsset(url: localURL)
    let durSec = CMTimeGetSeconds(asset.duration)
    let durationUs = durSec.isFinite && durSec > 0 ? Int64(durSec * 1_000_000.0) : 0
    var width = 0
    var height = 0
    if let track = asset.tracks(withMediaType: .video).first {
      let transformed = track.naturalSize.applying(track.preferredTransform)
      width = Int(abs(transformed.width))
      height = Int(abs(transformed.height))
    }
    return [
      "path": localURL.path,
      "relative_path": relativePath,
      "duration_us": durationUs,
      "width": width,
      "height": height,
    ]
  }

  /// Deterministic FNV-1a 64-bit hex hash (stable across launches, unlike Swift's randomized hashValue).
  private func fnv1a64Hex(_ input: String) -> String {
    var hash: UInt64 = 0xcbf29ce484222325
    for byte in input.utf8 {
      hash ^= UInt64(byte)
      hash = hash &* 0x100000001b3
    }
    return String(format: "%016llx", hash)
  }

  private func resolveToPersistentURL(uriString: String, projectId: String = "default") -> (URL, String) {
    let srcURL = uriString.hasPrefix("file://")
      ? (URL(string: uriString) ?? URL(fileURLWithPath: String(uriString.dropFirst(7))))
      : URL(fileURLWithPath: uriString)
    // Short-circuit if the file already lives inside persistent KadrStudio/projects storage.
    if srcURL.path.contains("/KadrStudio/projects/"),
       FileManager.default.fileExists(atPath: srcURL.path) {
      let rel = srcURL.path.components(separatedBy: "/media/").last.map { "media/\($0)" } ?? srcURL.lastPathComponent
      return (srcURL, rel)
    }
    let needsStop = srcURL.startAccessingSecurityScopedResource()
    defer {
      if needsStop {
        srcURL.stopAccessingSecurityScopedResource()
      }
    }
    let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
      ?? URL(fileURLWithPath: NSTemporaryDirectory())
    let safeProj = projectId
      .replacingOccurrences(of: "[^a-zA-Z0-9._-]", with: "_", options: .regularExpression)
    let projDir = safeProj.isEmpty ? "default" : safeProj
    let mediaDir = appSupport
      .appendingPathComponent("KadrStudio/projects/\(projDir)/media", isDirectory: true)
    try? FileManager.default.createDirectory(at: mediaDir, withIntermediateDirectories: true)
    let ext = srcURL.pathExtension.isEmpty ? "mp4" : srcURL.pathExtension
    let fileName = "\(fnv1a64Hex(uriString)).\(ext)"
    let dstURL = mediaDir.appendingPathComponent(fileName)
    if FileManager.default.fileExists(atPath: dstURL.path) {
      return (dstURL, "media/\(fileName)")
    }
    do {
      try FileManager.default.copyItem(at: srcURL, to: dstURL)
      return (dstURL, "media/\(fileName)")
    } catch {
      print("[MEDIA] failed to copy \(uriString) to persistent dir: \(error.localizedDescription)")
      return (srcURL, srcURL.lastPathComponent)
    }
  }

  func loadVideo(
    path: String,
    positionMs: Int,
    speed: Float,
    volume: Float,
    muted: Bool,
    playing: Bool
  ) -> Bool {
    let (resolvedURL, _) = resolveToPersistentURL(uriString: path)
    let targetVol: Float = muted ? 0.0 : min(max(volume, 0.0), 1.0)
    let targetSpeed: Float = min(max(speed, 0.1), 8.0)

    if currentVideoPath == resolvedURL.path, let player = videoPlayer {
      player.volume = targetVol
      let rawSec = CMTimeGetSeconds(player.currentTime())
      let currentMs = rawSec.isFinite ? Int(rawSec * 1000.0) : positionMs
      if abs(currentMs - positionMs) > 180 {
        seekVideo(positionMs: positionMs)
      }
      if playing {
        player.playImmediately(atRate: targetSpeed)
      } else {
        player.pause()
      }
      return true
    }

    releaseVideoPlayer()
    let item = AVPlayerItem(url: resolvedURL)
    let attrs: [String: Any] = [
      kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
      kCVPixelBufferMetalCompatibilityKey as String: true,
    ]
    let output = AVPlayerItemVideoOutput(pixelBufferAttributes: attrs)
    item.add(output)

    let player = AVPlayer(playerItem: item)
    player.volume = targetVol
    player.actionAtItemEnd = .pause

    videoPlayer = player
    videoOutput = output
    currentVideoPath = resolvedURL.path
    itemStatusObserver = item.observe(\.status, options: [.new]) { observedItem, _ in
      if observedItem.status == .failed {
        let msg = observedItem.error?.localizedDescription ?? "Unknown AVPlayerItem error"
        print("[DECODER] AVPlayerItem failed for \(resolvedURL.lastPathComponent): \(msg)")
      }
    }

    let link = CADisplayLink(target: self, selector: #selector(onDisplayLinkTick))
    link.add(to: .main, forMode: .common)
    displayLink = link

    seekVideo(positionMs: positionMs)
    if playing {
      player.playImmediately(atRate: targetSpeed)
    } else {
      player.pause()
    }
    return true
  }

  func seekVideo(positionMs: Int) {
    guard let player = videoPlayer else { return }
    var safeSec = Double(max(0, positionMs)) / 1000.0
    if let item = player.currentItem {
      let durSec = CMTimeGetSeconds(item.duration)
      if durSec.isFinite && durSec > 0 {
        safeSec = min(safeSec, durSec)
      }
    }
    if seekInFlight {
      pendingSeekMs = Int(safeSec * 1000.0)
      return
    }
    seekInFlight = true
    let target = CMTime(seconds: safeSec, preferredTimescale: 1000)
    player.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] _ in
      guard let self = self else { return }
      self.seekInFlight = false
      self.pullLatestVideoFrame()
      if let nextMs = self.pendingSeekMs {
        self.pendingSeekMs = nil
        self.seekVideo(positionMs: nextMs)
      }
    }
  }

  func playVideo(positionMs: Int, speed: Float, volume: Float, muted: Bool) {
    guard let player = videoPlayer else { return }
    player.volume = muted ? 0.0 : min(max(volume, 0.0), 1.0)
    let rawSec = CMTimeGetSeconds(player.currentTime())
    let currentMs = rawSec.isFinite ? Int(rawSec * 1000.0) : positionMs
    if abs(currentMs - positionMs) > 180 {
      seekVideo(positionMs: positionMs)
    }
    player.playImmediately(atRate: min(max(speed, 0.1), 8.0))
  }

  func pauseVideo() {
    videoPlayer?.pause()
    pullLatestVideoFrame()
  }

  func setVideoParams(speed: Float, volume: Float, muted: Bool) {
    guard let player = videoPlayer else { return }
    player.volume = muted ? 0.0 : min(max(volume, 0.0), 1.0)
    if player.timeControlStatus == .playing {
      player.rate = min(max(speed, 0.1), 8.0)
    }
  }

  @objc private func onDisplayLinkTick() {
    pullLatestVideoFrame()
  }

  private func pullLatestVideoFrame() {
    guard let output = videoOutput, let item = videoPlayer?.currentItem else { return }
    let time = item.currentTime()
    if output.hasNewPixelBuffer(forItemTime: time),
       let pb = output.copyPixelBuffer(forItemTime: time, itemTimeForDisplay: nil) {
      updatePreviewBuffer(pb)
    }
  }

  private func releaseVideoPlayer() {
    // Hold-Last-Valid-Frame: keep latestPixelBuffer intact across clip switches, seeks, and errors.
    itemStatusObserver?.invalidate()
    itemStatusObserver = nil
    seekInFlight = false
    pendingSeekMs = nil
    displayLink?.invalidate()
    displayLink = nil
    videoPlayer?.pause()
    videoPlayer = nil
    videoOutput = nil
    currentVideoPath = nil
  }

  // MARK: - Hardware Decode

  func configureDecoder(formatDescription: CMVideoFormatDescription) -> OSStatus {
    let destAttrs: [CFString: Any] = [
      kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
      kCVPixelBufferMetalCompatibilityKey: true,
      kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any],
    ]

    var callback = VTDecompressionOutputCallbackRecord(
      decompressionOutputCallback: { refCon, _, status, _, imageBuffer, _, _ in
        guard status == noErr, let refCon = refCon, let pixelBuffer = imageBuffer else { return }
        let bridge = Unmanaged<VideoToolboxBridge>.fromOpaque(refCon).takeUnretainedValue()
        bridge.updatePreviewBuffer(pixelBuffer)
      },
      decompressionOutputRefCon: Unmanaged.passUnretained(self).toOpaque()
    )

    var session: VTDecompressionSession?
    let status = VTDecompressionSessionCreate(
      allocator: kCFAllocatorDefault,
      formatDescription: formatDescription,
      decoderSpecification: nil,
      imageBufferAttributes: destAttrs as CFDictionary,
      outputCallback: &callback,
      decompressionSessionOut: &session
    )
    if status == noErr {
      decompressionSession = session
    }
    return status
  }

  // MARK: - Hardware Encode

  func configureEncoder(
    outputURL: URL,
    width: Int32,
    height: Int32,
    fps: Int32,
    bitrateBps: Int,
    hevc: Bool
  ) -> Bool {
    teardownEncoder()
    let codecType: CMVideoCodecType = hevc ? kCMVideoCodecType_HEVC : kCMVideoCodecType_H264

    var session: VTCompressionSession?
    let status = VTCompressionSessionCreate(
      allocator: kCFAllocatorDefault,
      width: width,
      height: height,
      codecType: codecType,
      encoderSpecification: nil,
      imageBufferAttributes: nil,
      compressedDataAllocator: nil,
      outputCallback: nil,
      refcon: nil,
      compressionSessionOut: &session
    )
    guard status == noErr, let compSession = session else { return false }

    VTSessionSetProperty(compSession, key: kVTCompressionPropertyKey_RealTime, value: kCFBooleanFalse)
    VTSessionSetProperty(compSession, key: kVTCompressionPropertyKey_AverageBitRate, value: bitrateBps as CFNumber)
    VTSessionSetProperty(compSession, key: kVTCompressionPropertyKey_ExpectedFrameRate, value: fps as CFNumber)
    VTSessionSetProperty(compSession, key: kVTCompressionPropertyKey_MaxKeyFrameInterval, value: fps as CFNumber)
    VTCompressionSessionPrepareToEncodeFrames(compSession)
    compressionSession = compSession

    guard let writer = try? AVAssetWriter(outputURL: outputURL, fileType: .mp4) else {
      return false
    }
    let videoSettings: [String: Any] = [
      AVVideoCodecKey: hevc ? AVVideoCodecType.hevc : AVVideoCodecType.h264,
      AVVideoWidthKey: Int(width),
      AVVideoHeightKey: Int(height),
      AVVideoCompressionPropertiesKey: [
        AVVideoAverageBitRateKey: bitrateBps,
        AVVideoExpectedSourceFrameRateKey: Int(fps),
      ],
    ]
    let input = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
    input.expectsMediaDataInRealTime = false
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(
      assetWriterInput: input,
      sourcePixelBufferAttributes: [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
        kCVPixelBufferMetalCompatibilityKey as String: true,
      ]
    )
    guard writer.canAdd(input) else { return false }
    writer.add(input)
    writer.startWriting()
    writer.startSession(atSourceTime: .zero)

    assetWriter = writer
    writerInput = input
    pixelBufferAdaptor = adaptor
    return true
  }

  func cancelExport(outputURL: URL) {
    assetWriter?.cancelWriting()
    teardownEncoder()
    try? FileManager.default.removeItem(at: outputURL)
  }

  private func teardownEncoder() {
    if let session = compressionSession {
      VTCompressionSessionInvalidate(session)
      compressionSession = nil
    }
    writerInput = nil
    pixelBufferAdaptor = nil
    assetWriter = nil
  }

  private func teardownSessions() {
    releaseVideoPlayer()
    if let dec = decompressionSession {
      VTDecompressionSessionInvalidate(dec)
      decompressionSession = nil
    }
    teardownEncoder()
  }

  deinit {
    releasePreviewTexture()
  }
}

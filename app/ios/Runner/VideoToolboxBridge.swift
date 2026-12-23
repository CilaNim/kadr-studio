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

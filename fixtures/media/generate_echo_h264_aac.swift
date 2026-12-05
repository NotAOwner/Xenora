// SPDX-License-Identifier: GPL-3.0-or-later
// Generates the original synthetic H.264+AAC MP4 fixture used by the
// xenora-media multi-track decoder tests and the guest Media Foundation
// witness. All content is generated arithmetically; no external or
// proprietary media is used.
import AVFoundation
import CoreVideo
import Foundation

let output = URL(fileURLWithPath: CommandLine.arguments[1])
try? FileManager.default.removeItem(at: output)
let writer = try AVAssetWriter(outputURL: output, fileType: .mp4)

// Video: six distinct 32x32 H.264 frames at 30 Hz (exactly 0.2 seconds).
// Each frame is a uniform saturated color band pattern whose large regions
// survive H.264 quantization with bounded error.
let width = 32
let height = 32
let frameCount = 6
let rate: Int32 = 30
let videoSettings: [String: Any] = [
    AVVideoCodecKey: AVVideoCodecType.h264,
    AVVideoWidthKey: width,
    AVVideoHeightKey: height,
    AVVideoCompressionPropertiesKey: [AVVideoAllowFrameReorderingKey: false],
]
let videoInput = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
videoInput.expectsMediaDataInRealTime = false
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: videoInput, sourcePixelBufferAttributes: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
])

// Audio: AAC stereo 48 kHz encoded from a deterministic sine wave, exactly
// 0.2 seconds (9600 samples per channel). Left is 480 Hz, right is 960 Hz,
// both low amplitude so AAC quantization noise stays bounded.
let sampleRate = 48000
let channelCount = 2
let audioFrames = 9600
let audioSettings: [String: Any] = [
    AVFormatIDKey: kAudioFormatMPEG4AAC,
    AVSampleRateKey: sampleRate,
    AVNumberOfChannelsKey: channelCount,
]
let audioInput = AVAssetWriterInput(mediaType: .audio, outputSettings: audioSettings)
audioInput.expectsMediaDataInRealTime = false

guard writer.canAdd(videoInput), writer.canAdd(audioInput) else { fatalError("cannot add inputs") }
writer.add(videoInput)
writer.add(audioInput)
guard writer.startWriting() else { fatalError("cannot start writer") }
writer.startSession(atSourceTime: .zero)

func pixelBuffer(frame index: Int) throws -> CVPixelBuffer {
    var buffer: CVPixelBuffer?
    let status = CVPixelBufferCreate(kCFAllocatorDefault, width, height, kCVPixelFormatType_32BGRA, nil, &buffer)
    guard status == kCVReturnSuccess, let buffer else { throw NSError(domain: "fixture", code: Int(status)) }
    CVPixelBufferLockBaseAddress(buffer, [])
    defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
    let bytesPerRow = CVPixelBufferGetBytesPerRow(buffer)
    let base = CVPixelBufferGetBaseAddress(buffer)!
    // Frame `index` is uniform color (blue=index*40+99, green=200-index*20,
    // red=30+index*10) in the left half and its complement in the right half,
    // two large constant regions per frame.
    let blue = UInt8(64 + index * 16)
    let green = UInt8(160 - index * 8)
    let red = UInt8(96 + index * 8)
    for row in 0..<height {
        let line = base.advanced(by: row * bytesPerRow).assumingMemoryBound(to: UInt8.self)
        for column in 0..<width {
            let pixel = line.advanced(by: column * 4)
            if column < width / 2 {
                pixel[0] = blue
                pixel[1] = green
                pixel[2] = red
            } else {
                pixel[0] = 255 - blue
                pixel[1] = 255 - green
                pixel[2] = 255 - red
            }
            pixel[3] = 255
        }
    }
    return buffer
}

for index in 0..<frameCount {
    while !videoInput.isReadyForMoreMediaData { Thread.sleep(forTimeInterval: 0.001) }
    let buffer = try pixelBuffer(frame: index)
    let time = CMTime(value: CMTimeValue(index), timescale: rate)
    guard adaptor.append(buffer, withPresentationTime: time) else { fatalError("video append failed") }
}
videoInput.markAsFinished()

// Audio samples: interleaved signed 16-bit PCM, sine waves.
var pcm = [Int16](repeating: 0, count: audioFrames * channelCount)
for frame in 0..<audioFrames {
    let t = Double(frame) / Double(sampleRate)
    let left = Int16((sin(2.0 * .pi * 480.0 * t) * 8000.0).rounded())
    let right = Int16((sin(2.0 * .pi * 960.0 * t) * 8000.0).rounded())
    pcm[frame * 2] = left
    pcm[frame * 2 + 1] = right
}
let bytesPerFrame = channelCount * 2
let blockBytes = 1024 * bytesPerFrame
var offset = 0
while offset < audioFrames {
    while !audioInput.isReadyForMoreMediaData { Thread.sleep(forTimeInterval: 0.001) }
    let frames = min(1024, audioFrames - offset)
    let byteCount = frames * bytesPerFrame
    var block: CMBlockBuffer?
    let status = CMBlockBufferCreateWithMemoryBlock(
        allocator: kCFAllocatorDefault,
        memoryBlock: nil,
        blockLength: byteCount,
        blockAllocator: kCFAllocatorDefault,
        customBlockSource: nil,
        offsetToData: 0,
        dataLength: byteCount,
        flags: 0,
        blockBufferOut: &block
    )
    guard status == kCMBlockBufferNoErr, let block else { fatalError("block creation failed") }
    pcm.withUnsafeMutableBytes { raw in
        let src = raw.baseAddress!.advanced(by: offset * bytesPerFrame)
        CMBlockBufferReplaceDataBytes(with: src, blockBuffer: block, offsetIntoDestination: 0, dataLength: byteCount)
    }
    var timing = CMSampleTimingInfo(
        duration: CMTime(value: CMTimeValue(frames), timescale: CMTimeScale(sampleRate)),
        presentationTimeStamp: CMTime(value: CMTimeValue(offset), timescale: CMTimeScale(sampleRate)),
        decodeTimeStamp: .invalid
    )
    var format: CMAudioFormatDescription?
    var asbd = AudioStreamBasicDescription(
        mSampleRate: Float64(sampleRate),
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
        mBytesPerPacket: UInt32(bytesPerFrame),
        mFramesPerPacket: 1,
        mBytesPerFrame: UInt32(bytesPerFrame),
        mChannelsPerFrame: UInt32(channelCount),
        mBitsPerChannel: 16,
        mReserved: 0
    )
    CMAudioFormatDescriptionCreate(allocator: kCFAllocatorDefault, asbd: &asbd, layoutSize: 0, layout: nil, magicCookieSize: 0, magicCookie: nil, extensions: nil, formatDescriptionOut: &format)
    guard let format else { fatalError("format creation failed") }
    var sample: CMSampleBuffer?
    CMSampleBufferCreateReady(allocator: kCFAllocatorDefault, dataBuffer: block, formatDescription: format, sampleCount: CMItemCount(frames), sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 0, sampleSizeArray: nil, sampleBufferOut: &sample)
    guard let sample else { fatalError("sample creation failed") }
    guard audioInput.append(sample) else { fatalError("audio append failed") }
    offset += frames
}
audioInput.markAsFinished()
let done = DispatchSemaphore(value: 0)
writer.finishWriting { done.signal() }
_ = done.wait(timeout: .now() + 10)
guard writer.status == .completed else { fatalError("writer failed: \(String(describing: writer.error))") }
print(output.path)

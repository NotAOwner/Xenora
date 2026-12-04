// SPDX-License-Identifier: GPL-3.0-or-later
// Generates the original synthetic H.264 fixture used by xenora-media tests.
import AVFoundation
import CoreVideo
import Foundation

let output = URL(fileURLWithPath: CommandLine.arguments[1])
try? FileManager.default.removeItem(at: output)
let writer = try AVAssetWriter(outputURL: output, fileType: .mov)
let width = 16
let height = 16
let frameCount = 6
let rate: Int32 = 30
let settings: [String: Any] = [
    AVVideoCodecKey: AVVideoCodecType.h264,
    AVVideoWidthKey: width,
    AVVideoHeightKey: height,
    AVVideoCompressionPropertiesKey: [AVVideoAllowFrameReorderingKey: false],
]
let input = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
input.expectsMediaDataInRealTime = false
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
])
guard writer.canAdd(input) else { fatalError("cannot add input") }
writer.add(input)
guard writer.startWriting() else { fatalError("cannot start writer") }
writer.startSession(atSourceTime: .zero)

func pixelBuffer(seed: UInt8) throws -> CVPixelBuffer {
    var buffer: CVPixelBuffer?
    let status = CVPixelBufferCreate(kCFAllocatorDefault, width, height, kCVPixelFormatType_32BGRA, nil, &buffer)
    guard status == kCVReturnSuccess, let buffer else { throw NSError(domain: "fixture", code: Int(status)) }
    CVPixelBufferLockBaseAddress(buffer, [])
    defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
    let bytesPerRow = CVPixelBufferGetBytesPerRow(buffer)
    let base = CVPixelBufferGetBaseAddress(buffer)!
    for row in 0..<height {
        let line = base.advanced(by: row * bytesPerRow).assumingMemoryBound(to: UInt8.self)
        for column in 0..<width {
            let pixel = line.advanced(by: column * 4)
            pixel[0] = seed
            pixel[1] = UInt8(truncatingIfNeeded: Int(seed) + row)
            pixel[2] = UInt8(truncatingIfNeeded: Int(seed) + column)
            pixel[3] = 255
        }
    }
    return buffer
}

for index in 0..<frameCount {
    while !input.isReadyForMoreMediaData { Thread.sleep(forTimeInterval: 0.001) }
    let buffer = try pixelBuffer(seed: UInt8(index * 20 + 1))
    let time = CMTime(value: CMTimeValue(index), timescale: rate)
    guard adaptor.append(buffer, withPresentationTime: time) else { fatalError("append failed") }
}
input.markAsFinished()
let done = DispatchSemaphore(value: 0)
writer.finishWriting { done.signal() }
_ = done.wait(timeout: .now() + 10)
guard writer.status == .completed else { fatalError("writer failed: \(String(describing: writer.error))") }
print(output.path)

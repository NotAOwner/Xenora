# Host audio/video synchronization core

`xenora-media` is an original host-side middleware core for deterministic
timestamp synchronization. It uses an audio sample clock as the master clock
and makes bounded decisions for decoded video frames supplied in presentation
order. The synchronization core is safe Rust. The crate also contains a narrow
native media boundary in `native`; object ownership, CoreFoundation types and
VideoToolbox calls are confined to that module rather than distributed through
the synchronizer.

This is not a Media Foundation implementation. It has no guest ABI, COM object,
`IMFSourceReader`, `IMFAttributes`, byte stream, protected-content path or Xbox
compatibility claim. Its purpose is to provide testable host media primitives
that a future, separately coordinated loader integration may use.

## Time and master clock

Media timestamps use 100-nanosecond integer units. A stream duration may be
zero, which explicitly models a zero-duration stream. Nonzero streams are
bounded to twenty-four hours. The audio sample rate must be between 8,000 and
384,000 Hz.

The master position is computed from the total sample count with exact integer
arithmetic. A single-sample position is truncated to whole 100-nanosecond
units, but the truncation is recomputed from the total count rather than added
to the previous position. Rounding therefore does not accumulate. One call may
advance at most ten minutes of samples at the configured rate. The clock clamps
at the declared stream duration instead of running past it or overflowing.
Pausing makes clock advancement a no-op; resuming continues from the same
position.

## Timestamped frame queue

A caller supplies opaque frame identifiers, presentation timestamps and positive
frame durations. The bounded queue accepts at most 32 frames by default; a
smaller capacity may be configured. Validation rejects:

- zero-duration frames;
- frame durations above sixty seconds;
- timestamp arithmetic overflow;
- frames extending beyond the stream duration;
- regressed or overlapping presentation timestamps;
- frames queued after input was finished;
- frames in a zero-duration stream;
- a full queue.

Gaps between frames are permitted because real video streams may be sparse.
The caller owns compressed-bitstream parsing and decode ordering and must feed
frames in presentation order.

## Decisions

`AvSynchronizer::evaluate` is deterministic and stateful. It returns one of:

- `WaitingForFrame` when input is unfinished and no frame is queued;
- `Paused` while playback is paused;
- `Hold` when the next frame is in the future, or after the final presented
  frame until its duration expires;
- `Present` when the frame is due, including lateness up to the configured
  tolerance;
- `Drop` when the master clock is beyond the frame end plus that tolerance;
- `LoopRestarted` after end of input when a finite or infinite loop remains;
- `EndOfStream` when input is finished, the queue is empty, the final frame
  duration has expired and no loop remains.

`Present` and `Drop` consume one frame. `Hold` does not. While a presented
frame remains inside its duration, an empty queue still reports `Hold` for that
frame; `WaitingForFrame` means there is no active frame either. The default
lateness tolerance is 20 ms and may be configured up to ten seconds. A stale
frame is dropped when a queued newer frame is already due, even if the stale
frame is inside that tolerance. This is a host-side scheduling policy, not a
real-time guarantee and not a Windows Media Foundation compatibility claim.

## Seek, pause and looping

`seek_units` accepts positions inside the declared stream duration, clears
not-yet-presented frames, forgets the finished-input state and moves the master
clock to that position. The caller is responsible for replacing its decoder or
reader and feeding replacement frames after the seek. Out-of-range seeks fail
without changing state.

`LoopMode::Count(n)` means `n` additional passes after the first pass.
`LoopMode::Forever` repeats indefinitely. At a loop restart the clock returns
to zero and the input-finished state is cleared so the caller can queue the
same presentation timestamps for the new pass. Zero-duration streams cannot
loop because they would never make progress.

## Lifecycle and concurrency

The synchronizer is internally synchronized and may be cloned or shared between
producer and clock threads. `close` expires subsequent operations. A poisoned
lock is reported rather than hidden. The core performs bounded work per call;
it does not spawn threads, sleep or block a UI or render thread.

## Bounded PCM input

`pcm::WavPcmReader` accepts original canonical RIFF/WAVE input containing
integer PCM16 samples. The whole file is validated before any sample is exposed.
The input is bounded to 64 MiB; mono and stereo streams between 8,000 and
384,000 Hz are accepted. The reader checks the RIFF size, chunk truncation,
duplicate `fmt` or `data` chunks, PCM format tag, bit depth, byte rate, block
alignment and whole-frame data length. Unknown chunks, including odd-sized
chunks with padding, are skipped without interpreting their contents.

Blocks are bounded to 480,000 frames. Positions and durations are computed in
100-nanosecond units with exact integer arithmetic rather than accumulated
floating-point time. The reader exposes reset, end-of-stream and short final
blocks explicitly. Compressed audio, floating-point WAV, extensible formats,
more than two channels and embedded MP4 audio are not implemented.

## Native VideoToolbox input

`native::NativeVideoDecoder` is a host-only synchronous decoder for original
local H.264 video. AVFoundation reads compressed samples from a regular local
MOV, MP4 or M4V file; Xenora does not implement its own MP4 demuxer in this
slice. The input file is bounded to 64 MiB and must have one video track. Each
compressed sample must contain exactly one frame and at most 16 MiB. At most 64
marker-only samples may be skipped. Encoded dimensions are bounded to 4096 in
each axis.

The decoder passes the compressed `CMSampleBuffer` directly to an explicit
VideoToolbox decompression session. The session specification requires a
hardware accelerated decoder and Xenora verifies the
`UsingHardwareAcceleratedVideoDecoder` property after creation. Decode flags
leave asynchronous and temporal processing disabled, so output completion is
synchronous with the decode call. No decode thread or real-time playback loop
is created.

A frame is exposed only after validation shows that:

- the compressed sample data was ready and its format is H.264 (`avc1`);
- the decoded output exists and is backed by an IOSurface;
- decoded dimensions match the encoded format description;
- the output presentation timestamp and duration exactly match the compressed
  sample after conversion to 100-nanosecond units;
- the output pixel buffer is retained for at least as long as the public frame
  metadata.

The current evidence validates decode success, hardware selection, dimensions,
IOSurface backing and timestamps. It does not yet compare decoded luminance or
chroma sample values with an independent reference. H.265/HEVC, B-frame
reordering, multi-frame samples, compressed audio, AAC, embedded PCM in MOV,
seeking, streaming/network input, protected content and renderer integration
remain unsupported.

## A/V synchronization evidence

The original fixtures in `fixtures/media` are synthetic and locally generated.
The MOV contains six 16×16 H.264 frames at exact 30 Hz presentation times with
frame reordering disabled. The WAV contains 9,600 stereo PCM16 frames at
48,000 Hz, exactly 0.2 seconds. Every video frame boundary is exactly 1,600
audio samples.

The native integration test decodes all six frames through VideoToolbox on the
host hardware and feeds their timestamps into `AvSynchronizer`. At each exact
frame boundary the audio-master decision is `Present` with zero lateness. The
test therefore checks frame-exact host synchronization without accumulating
floating-point or truncation drift. It is not a real-time playback guarantee
and does not use commercial media.

## Verification

The crate tests cover exact non-accumulating clock conversion, hold, present,
late-present and drop boundaries, malformed timestamps, stream-duration bounds,
queue capacity, EOF after the final frame duration, pause/resume, seek reset
and rejection, finite looping, zero-duration behavior, close expiry, concurrent
producer/clock use, and 10,000 sequential frame-decision cycles. A deterministic
512-case adversarial timestamp corpus compares acceptance with an independent
validation predicate across overflow, overlap, stream-end, queue-capacity and
extreme-duration inputs. The concurrency regression also bounds producer waits
and yields in the consumer loop so scheduler starvation fails explicitly instead
of hanging the test.

PCM tests cover the repository fixture, exact positions and block boundaries,
unknown odd-sized chunks, malformed formats, duplicate chunks, reset behavior
and end of stream. Native tests cover hardware VideoToolbox decode of all six
original frames, hardware-property verification, IOSurface backing, dimension
validation, exact frame-boundary synchronization against the PCM sample clock,
and rejection of wrong file shapes before decode.

Local verification command:

```text
cargo test --locked -p xenora-media
```

Evidence is original synthetic media on Apple Silicon only. It does not
establish independent pixel correctness, Windows behavior, Xbox behavior or
commercial-title media compatibility.

## Guest Media Foundation source reader

The loader implements a bounded `mfplat.dll`/`mfreadwrite.dll` COM slice over
the native decode boundary. `MFStartup` admits `MFSTARTUP_FULL` and
`MFSTARTUP_NOSOCKET` with process reference counting; unbalanced `MFShutdown`
is an HRESULT failure rather than a halt. `IMFMediaBuffer`, `IMFSample`,
`IMFMediaType` and memory-backed `IMFByteStream` objects follow the public
vtable layouts from Microsoft Learn. `MFCreateSourceReaderFromURL` resolves
strictly inside the synthetic `C:`/`P:` drives (traversal and non-VFS schemes
are refused) and `MFCreateSourceReaderFromByteStream` reads VFS-backed byte
streams created by `MFCreateFile`; no guest IStream model exists, so
`MFCreateMFByteStreamOnStream` is an explicit `E_NOTIMPL` stub.

`IMFSourceReader` decodes H.264 video into 32-bit RGB payloads and AAC audio
into interleaved PCM16 through the clean-room xenora-media boundary, with
exact 100-nanosecond timestamps, the exact container duration through
`GetPresentationAttribute`, bounded `SetCurrentPosition` seeking that
repositions both tracks atomically, stream selection and `Flush`. Because the
decode output formats are fixed, media type negotiation validates the
requested format rather than reconfiguring the pipeline, and only
reader-created media type objects can be introspected; foreign COM objects
are refused with `MF_E_INVALIDMEDIATYPE`. The original PE32+ witness verifies
decoded pixels inside the documented bounded tolerance of 16 per channel
(the measured limited-range-YUV roundtrip error is at most 13) and audio
energy conformance on both the ARM64 dynamic binary translator and the
x86-64 interpreter. It then composes the decoded payload end to end: each of
three frames is swizzled into RGBA byte order, uploaded as a sampled texture,
drawn by the translated RDNA2 pipeline into the swapchain back buffer and
presented through IDXGISwapChain with monotonically increasing presentation
counts, validated on native Metal under both CPU engines with the Metal
debug layer and shader validation enabled; the decoded PCM16 audio is
converted to float32 and written through a WASAPI render client in bounded
pieces. Composition validates call ordering and presentation counts; the
pixel-exactness proof lives in the decode verification itself. There is no
network streaming, no transforms and no protected content.

Open question: in this usage the non-indexed `XenoraDraw` export rejects the
fullscreen triangle with an invalid-argument-mapped HRESULT, so the witness
draws through `XenoraDrawIndexed` with an explicit three-vertex index list.
Whether the non-indexed path carries a latent validation defect is
undiagnosed and tracked here rather than hidden.

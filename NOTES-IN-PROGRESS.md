# MF source reader campaign — working notes (delete before PR)

## State
- Phase 1 committed: xenora-media multi-track decode + tests green (4/4 avdecode).
- Phase 2 committed: mfreadwrite.rs object system (Buffer/Sample/MediaType/ByteStream/Reader),
  mfplat factories (MFCreateMemoryBuffer/Aligned/Sample/File), reader factories
  (FromURL/FromByteStream), MFStartup FULL admitted.
- MFCreateMediaType/MFCreateAttributes REMAIN owned by mf_attributes.rs (do not override —
  runtime_file_types.rs calls method services under xenora_mf_attributes.dll directly).
- SetCurrentMediaType is bounded: only reader-created types are introspectable.
  Witness positive path: GetCurrentMediaType/GetNativeMediaType objects + re-set.
  Negative path: foreign mf_attributes type must be refused MF_E_INVALIDMEDIATYPE.

## Next
- runtime_file_types test must still pass (verify).
- Phase 3: fixtures/pe/guest-media-foundation.c witness + build script + harness.
  MP4 already embedded in guest-media-foundation-mp4.h (3412 bytes, regenerated fixture).
  Witness writes mp4 into C:\ via CreateFileW/WriteFile, then MF opens C:\echo-av.mp4.
  Slots: reader QI0/AR1/Rel2/GetStreamSelection3/SetStreamSelection4/GetNativeMediaType5/
  GetCurrentMediaType6/SetCurrentMediaType7/SetCurrentPosition8/ReadSample9/Flush10/
  GetServiceForStream11/GetPresentationAttribute12. Sample: GetSampleTime35/Duration37/
  GetBufferCount39/GetBufferByIndex40/ConvertToContiguous41/CopyToBuffer46. Buffer:
  Lock3/Unlock4/GetCurrentLength5/SetCurrentLength6/GetMaxLength7. MediaType:
  GetUINT32=7/GetUINT64=8/GetGUID=10/SetGUID=24/GetMajorType33.
  MF calls: MFStartup(0x20070,0 FULL). PROPVARIANT SetCurrentPosition: VT_I8=20, value at +8.
  GetPresentationAttribute: source IID = IID_IMFMediaSource {279a808d-aec7-40c8-9c6b-a6b492c78a66}
  (bytes already in IID_MEDIA_SOURCE), key = PD_DURATION, out propvariant VT_UI8=21 val at +8.
  ReadSample stack args: rcx=reader rdx=streamindex r8=control r9=out-stream, stack0=out-flags,
  stack1=out-timestamp, stack2=out-sample.
  Duration expected: 2000000 (0.2s). Video: 6 frames ts 0,333333,... 32x32 RGB32 payload
  BGRA memory order; frame i left color B=(64+16i) G=(160-8i) R=(96+8i), right=255-each,
  tolerance 16. Audio: PCM16 48k stereo interleaved, ~9600 frames total across chunks,
  250Hz left 280Hz right amplitude ~12000.
  Seek test: SetCurrentPosition 500000 (VT_I8) then first video ts must be >=500000.
  EOF: flags bit0 ENDOFSTREAM. ANY=0xfffffffe FVIDEO=0xfffffffc FAUDIO=0xfffffffd.
  Negative: D:\x.mp4 -> ERROR_PATH_NOT_FOUND(0x80070003); C:\missing.mp4 -> 0x80070002;
  C:\..\x -> E_ACCESSDENIED(0x80070005); bad stream idx -> MF_E_INVALIDSTREAMNUMBER(0xc00d36b3);
  null out -> E_POINTER(0x80004003); foreign type SetCurrentMediaType -> 0xc00d36b4.
- DXGI/WASAPI integration section: reuse fixtures/pe/guest-dxgi-present.c patterns +
  wasapi/entry.c — implement if budget allows; document honestly otherwise.
- Phase 4: docs/audits/PR catminou4:feat/mf-source-reader-av-decode, Closes #2373.

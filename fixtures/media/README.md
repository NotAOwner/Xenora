# Original synthetic media fixtures

`echo-h264-16x16-6f.mov` is generated locally by
`generate_echo_avsync.swift` with AVAssetWriter. It contains six original
16×16 H.264 frames at exact 1/30 second presentation timestamps, with frame
reordering disabled. No external or proprietary media is used.

`echo-pcm-48k-stereo.wav` is generated deterministically by
`generate_echo_pcm.py`: 9,600 stereo PCM16 frames at 48 kHz, exactly
0.2 seconds. The left and right channels are distinct low-amplitude 250 Hz
and 280 Hz sine waves. The matching video duration is also 0.2 seconds.

Regeneration commands from this directory are:

```sh
swiftc generate_echo_avsync.swift -o /tmp/generate_echo_avsync
/tmp/generate_echo_avsync echo-h264-16x16-6f.mov
python3 generate_echo_pcm.py echo-pcm-48k-stereo.wav
```

These fixtures are test inputs only. They make no claim about commercial media,
protected content, Xbox formats or guest compatibility.

#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Generate the original deterministic stereo PCM synchronization fixture."""

import math
from pathlib import Path
import struct
import sys
import wave

RATE = 48_000
FRAMES = 9_600
AMPLITUDE = 12_000
LEFT_HZ = 250.0
RIGHT_HZ = 280.0


def sample(frequency: float, index: int) -> int:
    return round(AMPLITUDE * math.sin(2.0 * math.pi * frequency * index / RATE))


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {sys.argv[0]} OUTPUT.wav")
    output = Path(sys.argv[1])
    frames = bytearray()
    for index in range(FRAMES):
        frames += struct.pack("<hh", sample(LEFT_HZ, index), sample(RIGHT_HZ, index))
    with wave.open(str(output), "wb") as wav:
        wav.setnchannels(2)
        wav.setsampwidth(2)
        wav.setframerate(RATE)
        wav.writeframes(bytes(frames))


if __name__ == "__main__":
    main()

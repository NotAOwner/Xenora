// SPDX-License-Identifier: GPL-3.0-or-later

using Callback = int (*)();
static Callback callback;

extern "C" __declspec(dllexport) void SetCallback(Callback value) {
    callback = value;
}

namespace Diagnostics {
__declspec(dllexport) __declspec(noinline) int Walk() {
    // Force a real, non-leaf Win64 frame with a compiler-generated unwind entry.
    volatile int marker = 0x4d44;
    const int result = callback();
    return marker == 0x4d44 ? result : 250;
}
}

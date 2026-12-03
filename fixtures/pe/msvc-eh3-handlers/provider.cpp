// SPDX-License-Identifier: GPL-3.0-or-later
// Original provider for nested Microsoft x64 EH3 handler-order throws.

extern "C" __declspec(dllexport) __declspec(noinline) void ThrowNestedScalar(int value) {
    throw value;
}

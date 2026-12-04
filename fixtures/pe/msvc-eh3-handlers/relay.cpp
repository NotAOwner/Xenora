// SPDX-License-Identifier: GPL-3.0-or-later
// Original relay DLL for nested Microsoft x64 EH3 handler-order throws.

extern "C" __declspec(dllimport) void ThrowNestedScalar(int);

extern "C" __declspec(dllexport) __declspec(noinline) void RelayNestedScalar(int value) {
    ThrowNestedScalar(value);
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Original executable verifying nested Microsoft x64 EH3 handler order and
// the lifetime of objects outside the selected try range.

using u32 = unsigned int;

extern "C" {
__declspec(dllimport) __declspec(noreturn) void ExitProcess(u32);
__declspec(dllimport) void RelayNestedScalar(int);
}

static volatile u32 destructions[8];
static volatile u32 destruction_count;

struct Marker {
    explicit Marker(u32 value) : value(value) {}
    ~Marker() {
        destructions[destruction_count] = value;
        destruction_count = destruction_count + 1;
    }
    u32 value;
};

static void reset() {
    for (u32 index = 0; index != 8; ++index) destructions[index] = 0;
    destruction_count = 0;
}

static bool order3(u32 a, u32 b, u32 c) {
    return destruction_count == 3 && destructions[0] == a && destructions[1] == b &&
           destructions[2] == c;
}

// The inner try has a mismatching unsigned clause before its matching int
// clause. Selecting that inner int handler keeps the outer-try object alive;
// it then leaves scope normally, followed by the object outside every try.
__declspec(noinline) static void inner_typed_after_mismatch() {
    Marker outside(1);
    try {
        Marker outer(2);
        try {
            Marker inner(3);
            RelayNestedScalar(61);
            ExitProcess(10);
        } catch (unsigned int) {
            ExitProcess(11);
        } catch (int value) {
            if (value != 61) ExitProcess(12);
            if (destruction_count != 1 || destructions[0] != 3) ExitProcess(13);
        }
    } catch (...) {
        ExitProcess(14);
    }
}

// Neither nested try clause matches. Search must fall through the nested
// ranges in order to the enclosing typed int handler. Both objects inside the
// outer try are cleaned before that handler; the outside object survives it.
__declspec(noinline) static void outer_typed_after_nested_mismatches() {
    Marker outside(11);
    try {
        Marker outer(12);
        try {
            Marker inner(13);
            RelayNestedScalar(62);
            ExitProcess(20);
        } catch (unsigned int) {
            ExitProcess(21);
        }
    } catch (double) {
        ExitProcess(22);
    } catch (int value) {
        if (value != 62) ExitProcess(23);
        if (destruction_count != 2 || destructions[0] != 13 || destructions[1] != 12)
            ExitProcess(24);
    }
}

// An outer ellipsis is the fallback after the inner mismatch. Cleanup still
// routes to the selected outer handler state rather than stopping in the inner
// catch state.
__declspec(noinline) static void outer_ellipsis_after_inner_mismatch() {
    Marker outside(21);
    try {
        Marker outer(22);
        try {
            Marker inner(23);
            RelayNestedScalar(63);
            ExitProcess(30);
        } catch (unsigned int) {
            ExitProcess(31);
        }
    } catch (...) {
        if (destruction_count != 2 || destructions[0] != 23 || destructions[1] != 22)
            ExitProcess(32);
    }
}

extern "C" void entry() {
    reset();
    inner_typed_after_mismatch();
    if (!order3(3, 2, 1)) ExitProcess(40);

    reset();
    outer_typed_after_nested_mismatches();
    if (!order3(13, 12, 11)) ExitProcess(41);

    reset();
    outer_ellipsis_after_inner_mismatch();
    if (!order3(23, 22, 21)) ExitProcess(42);

    ExitProcess(0);
}

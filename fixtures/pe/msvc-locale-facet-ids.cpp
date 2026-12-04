// SPDX-License-Identifier: GPL-3.0-or-later
//
// Original freestanding MSVC-ABI guest checking the process-wide locale facet
// identifier counter. The pinned public Microsoft STL sources define one
// writable `unsigned int _Id_cnt` (stl/src/locale0.cpp) and assign
// `++_Id_cnt` to a zero `locale::id` in `locale::id::operator size_t()`
// (stl/inc/xlocale), both under the locale lock. The expected values below
// come from that contract, not from the runtime under test.
//
// The caller imports the counter as data and the conversion operator as an
// ordinary member function: the object pointer arrives in RCX, and the result
// is a 64-bit `size_t`.

using u32 = unsigned int;
using u64 = unsigned long long;

extern "C" {
__declspec(dllimport) u32 id_counter __asm("?_Id_cnt@id@locale@std@@0HA");
struct LocaleId {
    u64 value;
};
__declspec(dllimport) u64 assign_id(LocaleId *) __asm("??Bid@locale@std@@QEAA_KXZ");
__declspec(dllimport) __declspec(noreturn) void ExitProcess(u32);
}

extern "C" void entry() {
    LocaleId first{};
    LocaleId second{};
    LocaleId preassigned{};
    preassigned.value = 9;

    if (id_counter != 0) ExitProcess(1);
    if (assign_id(&first) != 1) ExitProcess(2);
    if (first.value != 1) ExitProcess(3);
    if (id_counter != 1) ExitProcess(4);
    // A repeated call answers the stored id and consumes nothing.
    if (assign_id(&first) != 1) ExitProcess(5);
    if (id_counter != 1) ExitProcess(6);
    // A second object continues the same process-wide sequence.
    if (assign_id(&second) != 2) ExitProcess(7);
    if (second.value != 2 || id_counter != 2) ExitProcess(8);
    // A preassigned id is preserved and does not consume a value.
    if (assign_id(&preassigned) != 9) ExitProcess(9);
    if (id_counter != 2) ExitProcess(10);
    ExitProcess(0);
}

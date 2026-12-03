// SPDX-License-Identifier: GPL-3.0-or-later
// Original compiled guest for the non-adding `basic_ostream(_Uninitialized,
// bool)` constructors. Ordinary C++ constructs the three explicit
// specializations and a derived stream whose virtual base is default
// constructed first; the compiler chooses every runtime call. Exit status 0
// means every check passed; each other status names the first failed check.
#include "ostream.hpp"

static void check(bool condition, u32 status) {
    if (!condition) {
        ExitProcess(status);
    }
}

static void standalone_char() {
    std::ostream stream(std::_Noinit, false);
    Mirror* fields = reinterpret_cast<Mirror*>(&stream);
    check(fields->vbtable != nullptr, 10);
    check(fields->vbtable[0] == 0 && fields->vbtable[1] == 16, 11);
    check(fields->vtordisp == 0, 12);
    check(fields->vftable != nullptr && fields->vftable[0] != nullptr, 13);
    // The standalone `_Noinit` construction runs only the empty `basic_ios()`
    // and `ios_base()` constructors: every member keeps its zero initialiser.
    // `_Init`, which stores `skipws | dec`, precision six and a classic locale,
    // is reached only through `basic_ios::init`.
    check(fields->standard == 0 && fields->state == 0 && fields->exceptions == 0, 14);
    check(fields->flags == 0 && fields->reserved_flags == 0 && fields->precision == 0, 15);
    check(fields->width == 0 && fields->array == 0 && fields->callbacks == 0, 16);
    check(fields->locale == 0 && fields->streambuf == 0 && fields->tie == 0, 17);
    check(fields->fill == 0, 18);
}

// The wide and unsigned-short `basic_ios` destructors are outside the
// supported runtime surface, so these placement objects are deliberately not
// destroyed; only construction is under test.
static void standalone_wide() {
    alignas(16) unsigned char storage[sizeof(std::wostream)];
    std::wostream* stream = ::new (storage) std::wostream(std::_Noinit, false);
    u8* ios = base_of(stream);
    check(*reinterpret_cast<u64*>(ios + 8) == 0, 20);
    check(*reinterpret_cast<u32*>(ios + 16) == 0, 21);
    check(*reinterpret_cast<u32*>(ios + 24) == 0, 22);
    check(*reinterpret_cast<u64*>(ios + 32) == 0, 23);
    check(*reinterpret_cast<u64*>(ios + 64) == 0, 24);
    check(*reinterpret_cast<u64*>(ios + 72) == 0, 25);
    check(*reinterpret_cast<u16*>(ios + 88) == 0, 26);
}

static void standalone_unsigned_short() {
    alignas(16) unsigned char storage[sizeof(std::ushort_ostream)];
    std::ushort_ostream* stream = ::new (storage) std::ushort_ostream(std::_Noinit, false);
    u8* ios = base_of(stream);
    check(*reinterpret_cast<u32*>(ios + 16) == 0, 30);
    check(*reinterpret_cast<u32*>(ios + 24) == 0, 31);
    check(*reinterpret_cast<u64*>(ios + 32) == 0, 32);
    check(*reinterpret_cast<u64*>(ios + 64) == 0, 33);
    check(*reinterpret_cast<u64*>(ios + 72) == 0, 34);
    check(*reinterpret_cast<u16*>(ios + 88) == 0, 35);
}

// The buffer constructor for `unsigned short` uses the same two-byte fill
// member and raises badbit for the absent buffer.
static void unsigned_short_buffer() {
    alignas(16) unsigned char storage[sizeof(std::ushort_ostream)];
    std::ushort_ostream* stream = ::new (storage) std::ushort_ostream(nullptr);
    u8* ios = base_of(stream);
    check(*reinterpret_cast<u32*>(ios + 16) == 4, 40);
    check(*reinterpret_cast<u32*>(ios + 24) == 0x0201, 41);
    check(*reinterpret_cast<u64*>(ios + 72) == 0, 42);
    check(*reinterpret_cast<u16*>(ios + 88) == 0x20, 43);
}

// A derived stream initializes the virtual base itself and then calls the
// non-adding output constructor. The base's zero defaults must survive: a
// second default construction would allocate a locale and store the format
// flags, which the zero checks below would catch.
struct Derived : std::ostream {
    u64 tag;
    Derived() : std::basic_ios<char, std::char_traits<char>>(), std::ostream(std::_Noinit, false), tag(0x7A66) {}
};

static void inherited_base_is_preserved() {
    Derived derived;
    u8* ios = base_of(&derived);
    check(derived.tag == 0x7A66, 50);
    check(*reinterpret_cast<u32*>(ios + 16) == 0, 51);
    check(*reinterpret_cast<u32*>(ios + 24) == 0, 52);
    check(*reinterpret_cast<u64*>(ios + 32) == 0, 53);
    check(*reinterpret_cast<u64*>(ios + 48) == 0, 54);
    check(*reinterpret_cast<u64*>(ios + 64) == 0, 55);
    check(*reinterpret_cast<u64*>(ios + 72) == 0, 56);
    check(*reinterpret_cast<u8*>(ios + 88) == 0, 57);
}

void entry() {
    standalone_char();
    standalone_wide();
    standalone_unsigned_short();
    unsigned_short_buffer();
    inherited_base_is_preserved();
    ExitProcess(0);
}

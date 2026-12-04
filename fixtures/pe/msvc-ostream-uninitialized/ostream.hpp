// SPDX-License-Identifier: GPL-3.0-or-later
// Original declarations for the `basic_ostream(_Uninitialized, bool)` and
// `unsigned short` guests. The class shapes (a virtual `basic_ios` base, no
// `basic_ostream` data members) and the `_Uninitialized` tag follow only the
// pinned public Microsoft STL sources at commit
// 0cabaf3c7e0a73fe3040aabce40cd8833e80392b. No vendor header is included and
// no listed member has a body, so the compiler must emit the hidden
// most-derived constructor flag and call the runtime's exports exactly as an
// ordinary dllimport caller does.
#pragma once

using u8 = unsigned char;
using u16 = unsigned short;
using u32 = unsigned int;
using u64 = unsigned long long;
using i64 = long long;

extern "C" {
__declspec(dllimport) void ExitProcess(u32);
}

inline void* operator new(decltype(sizeof(0)), void* place) noexcept {
    return place;
}

// The derived stream's compiler-generated deleting destructor names this
// replaceable function even though no guest here deletes an object; defining it
// keeps the link closed without inventing an allocator.
void operator delete(void*, decltype(sizeof(0))) noexcept {}

namespace std {
enum _Uninitialized { _Noinit };

template <class Elem>
struct char_traits {};
template <class Elem, class Traits>
class basic_streambuf;

class __declspec(dllimport) ios_base {
public:
    typedef int fmtflags;
    typedef i64 streamsize;

    virtual ~ios_base() noexcept;

    fmtflags flags(fmtflags);
    streamsize precision(streamsize);
    streamsize width(streamsize);

protected:
    ios_base();

private:
    u64 standard_;
    u32 state_;
    u32 exceptions_;
    u32 flags_;
    i64 precision_;
    i64 width_;
    void* array_;
    void* callbacks_;
    void* locale_;
};

template <class Elem, class Traits>
class basic_ios : public ios_base {
public:
    typedef Elem char_type;

    ~basic_ios() noexcept override;
    char_type fill(char_type);

protected:
    basic_ios();

private:
    basic_streambuf<Elem, Traits>* buffer_;
    void* tie_;
    Elem fill_;
};

#pragma vtordisp(push, 2)
template <class Elem, class Traits>
class basic_ostream : virtual public basic_ios<Elem, Traits> {
public:
    explicit basic_ostream(basic_streambuf<Elem, Traits>* buffer, bool standard = false);
    basic_ostream(_Uninitialized, bool addit = true);
    ~basic_ostream() noexcept override;
};
#pragma vtordisp(pop)

extern template class __declspec(dllimport) basic_ios<char, char_traits<char>>;
extern template class __declspec(dllimport) basic_ostream<char, char_traits<char>>;
extern template class __declspec(dllimport) basic_ios<wchar_t, char_traits<wchar_t>>;
extern template class __declspec(dllimport) basic_ostream<wchar_t, char_traits<wchar_t>>;
extern template class __declspec(dllimport) basic_ios<unsigned short, char_traits<unsigned short>>;
extern template class __declspec(dllimport) basic_ostream<unsigned short, char_traits<unsigned short>>;

using ostream = basic_ostream<char, char_traits<char>>;
using wostream = basic_ostream<wchar_t, char_traits<wchar_t>>;
using ushort_ostream = basic_ostream<unsigned short, char_traits<unsigned short>>;
} // namespace std

using Streambuf = std::basic_streambuf<char, std::char_traits<char>>;

// Read-only mirror of a complete x64 `basic_ostream<char>`: vbtable pointer at
// 0, alignment at 8, the vtordisp word at 12 and the single virtual
// `basic_ios` base at 16.
struct Mirror {
    const int* vbtable; // 0
    u32 padding_before_vtordisp; // 8
    u32 vtordisp; // 12
    void** vftable; // 16
    u64 standard; // 24
    u32 state; // 32
    u32 exceptions; // 36
    u32 flags; // 40
    u32 reserved_flags; // 44
    u64 precision; // 48
    u64 width; // 56
    u64 array; // 64
    u64 callbacks; // 72
    u64 locale; // 80
    u64 streambuf; // 88
    u64 tie; // 96
    u8 fill; // 104
    u8 padding[7];
};
static_assert(sizeof(Mirror) == 112, "x64 basic_ostream<char> size");
static_assert(sizeof(std::ostream) == sizeof(Mirror), "compiler layout");
static_assert(__builtin_offsetof(Mirror, vtordisp) == 12, "vtordisp");
static_assert(__builtin_offsetof(Mirror, vftable) == 16, "virtual basic_ios");
static_assert(__builtin_offsetof(Mirror, flags) == 40, "flags");
static_assert(__builtin_offsetof(Mirror, precision) == 48, "precision");
static_assert(__builtin_offsetof(Mirror, locale) == 80, "locale");
static_assert(__builtin_offsetof(Mirror, streambuf) == 88, "streambuf");
static_assert(__builtin_offsetof(Mirror, fill) == 104, "fill");

// The virtual `basic_ios` base of an object with any layout, found through the
// object's own vbtable, so a derived class with extra members still works.
inline u8* base_of(void* object) {
    const int* vbtable = *reinterpret_cast<const int**>(object);
    return reinterpret_cast<u8*>(object) + vbtable[1];
}

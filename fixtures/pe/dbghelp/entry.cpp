// SPDX-License-Identifier: GPL-3.0-or-later

// Freestanding Microsoft x64 ABI fixture. Structures use the offsets in the
// public DbgHelp, WinNT and minidump headers. No SDK binaries are required.
using u8 = unsigned char;
using u16 = unsigned short;
using u32 = unsigned int;
using u64 = unsigned long long;
using Handle = u64;
using Callback = int (*)();
#define IMPORT extern "C" __declspec(dllimport)
IMPORT __declspec(noreturn) void ExitProcess(u32);
IMPORT Handle LoadLibraryA(const char *);
IMPORT u64 GetProcAddress(Handle, const char *);
IMPORT int FreeLibrary(Handle);
IMPORT Handle GetModuleHandleA(const char *);
IMPORT Handle GetCurrentProcess();
IMPORT Handle GetCurrentThread();
IMPORT u32 GetCurrentProcessId();
IMPORT u32 GetCurrentThreadId();
IMPORT u32 GetLastError();
IMPORT void RtlCaptureContext(void *);
IMPORT Handle CreateFileA(const char *, u32, u32, void *, u32, u32, Handle);
IMPORT int ReadFile(Handle, void *, u32, u32 *, void *);
IMPORT u32 GetFileSize(Handle, u32 *);
IMPORT int CloseHandle(Handle);
IMPORT int SymInitialize(Handle, const char *, int);
IMPORT int SymInitializeW(Handle, const wchar_t *, int);
IMPORT int SymCleanup(Handle);
IMPORT u32 SymGetOptions();
IMPORT u32 SymSetOptions(u32);
IMPORT int SymRefreshModuleList(Handle);
IMPORT u64 SymGetModuleBase64(Handle, u64);
IMPORT int SymGetModuleInfo64(Handle, u64, void *);
IMPORT int SymGetModuleInfoW64(Handle, u64, void *);
IMPORT int SymEnumerateModules64(Handle, int (*)(const char *, u64, void *), void *);
IMPORT int SymFromAddr(Handle, u64, u64 *, void *);
IMPORT int SymFromAddrW(Handle, u64, u64 *, void *);
IMPORT int SymFromName(Handle, const char *, void *);
IMPORT u32 UnDecorateSymbolName(const char *, char *, u32, u32);
IMPORT u32 UnDecorateSymbolNameW(const wchar_t *, wchar_t *, u32, u32);
IMPORT u64 SymFunctionTableAccess64(Handle, u64);
IMPORT int StackWalk64(u32, Handle, Handle, void *, void *, u64, u64, u64, u64);
IMPORT int MiniDumpWriteDump(Handle, u32, Handle, u32, void *, void *, void *);
#ifdef STATIC_PACKAGE
extern "C" const u8 __ImageBase[];
IMPORT void SetCallback(Callback);
namespace Diagnostics { __declspec(dllimport) int Walk(); }
#endif

#define CHECK(condition) do { if (!(condition)) return __LINE__; } while (0)
static constexpr char decorated[] = "?Walk@Diagnostics@@YAHXZ";
static constexpr char dll_name[] = "xenora_diagnostics.dll";
static constexpr char exe_name[] = "dbghelp.exe";
static constexpr char dump_name[] = "C:\\crash.dmp";
static constexpr u64 invalid_handle = ~0ull;
static constexpr u32 read_access = 0x80000000u;
static constexpr u32 write_access = 0x40000000u;
static constexpr u32 amd64 = 0x8664;
static constexpr u32 name_only = 0x1000;
static constexpr u32 export_flag = 0x200;
static constexpr u32 symbol_capacity = 128;
static Handle process, thread, exe, dll;
static u64 walk, expected_return, return_slot;
static __declspec(align(16)) u8 context[0x4d0], unwind_context[0x4d0], frame[264];
static __declspec(align(8)) u8 symbol[88 + symbol_capacity * 2], module_a[1680], module_w[3264];
static __declspec(align(8)) u8 exception_record[152];
static u64 exception_pointers[2];
static __declspec(align(8)) u8 exception_info[24];
static u8 dump[256 * 1024];
static char demangled[128];
static wchar_t wide_demangled[128];

static u32 read32(const void *p, u32 offset) {
    const auto *b = static_cast<const u8 *>(p) + offset;
    return u32(b[0]) | (u32(b[1]) << 8) | (u32(b[2]) << 16) | (u32(b[3]) << 24);
}
static u64 read64(const void *p, u32 offset) {
    return u64(read32(p, offset)) | (u64(read32(p, offset + 4)) << 32);
}
static void write32(void *p, u32 offset, u32 value) {
    auto *b = static_cast<u8 *>(p) + offset;
    for (u32 i = 0; i < 4; ++i) b[i] = u8(value >> (8 * i));
}
static void write64(void *p, u32 offset, u64 value) {
    write32(p, offset, u32(value));
    write32(p, offset + 4, u32(value >> 32));
}
static bool equal(const char *left, const char *right) {
    while (*left && *left == *right) { ++left; ++right; }
    return *left == *right;
}
static bool wide_equal(const u8 *left, const char *right) {
    while (*right && left[0] == u8(*right) && left[1] == 0) { left += 2; ++right; }
    return *right == 0 && left[0] == 0 && left[1] == 0;
}
static bool bytes_equal(const u8 *left, const u8 *right, u32 count) {
    for (u32 i = 0; i < count; ++i) if (left[i] != right[i]) return false;
    return true;
}
static void symbol_init() {
    write32(symbol, 0, 88);
    write32(symbol, 80, symbol_capacity);
}
static const u8 *pe_header(u64 base) {
    const auto *image = reinterpret_cast<const u8 *>(base);
    return image + read32(image, 0x3c);
}
static u32 image_size(u64 base) { return read32(pe_header(base), 24 + 56); }
static u32 timestamp(u64 base) { return read32(pe_header(base), 8); }
static u32 checksum(u64 base) { return read32(pe_header(base), 24 + 64); }

struct Enumeration { u32 count, seen; };
static int enumerate(const char *name, u64 base, void *user) {
    auto *result = static_cast<Enumeration *>(user);
    // Re-enter DbgHelp while the enumeration callback is running.
    if (!name || !*name || SymGetModuleBase64(process, base + 1) != base) return 0;
    if (base == exe) result->seen |= 1;
    if (base == dll) result->seen |= 2;
    ++result->count;
    return 1;
}

static int symbols() {
    CHECK(!SymInitialize(123, nullptr, 1));
    CHECK(SymInitialize(process, nullptr, 1));
    CHECK(!SymInitialize(process, nullptr, 1));
    CHECK(SymSetOptions(0x6) == 0x6 && SymGetOptions() == 0x6);
    CHECK(SymSetOptions(0) == 0 && SymGetOptions() == 0);
    CHECK(SymRefreshModuleList(process));
    CHECK(SymGetModuleBase64(process, walk + 1) == dll);
    CHECK(SymGetModuleBase64(process, 0x777777) == 0);
    write32(module_a, 0, sizeof(module_a));
    write32(module_w, 0, sizeof(module_w));
    CHECK(SymGetModuleInfo64(process, walk, module_a));
    CHECK(read64(module_a, 8) == dll && read32(module_a, 16) == image_size(dll));
    CHECK(read32(module_a, 20) == timestamp(dll) && read32(module_a, 24) == checksum(dll));
    CHECK(equal(reinterpret_cast<char *>(module_a + 68), dll_name));
    CHECK(equal(reinterpret_cast<char *>(module_a + 324), dll_name));
    CHECK(SymGetModuleInfoW64(process, walk, module_w));
    CHECK(read64(module_w, 8) == dll && read32(module_w, 16) == image_size(dll));
    CHECK(wide_equal(module_w + 100, dll_name) && wide_equal(module_w + 612, dll_name));
    Enumeration enumeration = {0, 0};
    CHECK(SymEnumerateModules64(process, enumerate, &enumeration));
    CHECK(enumeration.count == 2 && enumeration.seen == 3);
    u64 displacement = 99;
    symbol_init();
    CHECK(SymFromAddr(process, walk + 1, &displacement, symbol));
    CHECK(displacement == 1 && read64(symbol, 56) == walk && read64(symbol, 32) == dll);
    CHECK((read32(symbol, 40) & export_flag) != 0 && equal(reinterpret_cast<char *>(symbol + 84), decorated));
    symbol_init();
    CHECK(SymFromAddrW(process, walk + 2, &displacement, symbol));
    CHECK(displacement == 2 && read64(symbol, 56) == walk && wide_equal(symbol + 84, decorated));
    write32(symbol, 80, 2);
    displacement = 99;
    CHECK(!SymFromAddr(process, walk, &displacement, symbol) && displacement == 99);
    symbol_init();
    CHECK(SymFromName(process, decorated, symbol) && read64(symbol, 56) == walk);
    CHECK(SymSetOptions(0x400) == 0x400);
    CHECK(!SymFromAddr(process, walk, &displacement, symbol));
    CHECK(SymSetOptions(2) == 2);
    symbol_init();
    CHECK(SymFromAddr(process, walk, &displacement, symbol));
    CHECK(equal(reinterpret_cast<char *>(symbol + 84), "Diagnostics::Walk"));
    CHECK(SymSetOptions(0) == 0);
    CHECK(!SymFromAddr(process, 0x777777, &displacement, symbol));
    CHECK(GetLastError() == 126 || GetLastError() == 487);
    CHECK(UnDecorateSymbolName(decorated, demangled, sizeof(demangled), 0));
    CHECK(equal(demangled, "int __cdecl Diagnostics::Walk(void)"));
    CHECK(UnDecorateSymbolName(decorated, demangled, sizeof(demangled), 2));
    CHECK(equal(demangled, "int Diagnostics::Walk(void)"));
    CHECK(UnDecorateSymbolName(decorated, demangled, sizeof(demangled), name_only));
    CHECK(equal(demangled, "Diagnostics::Walk"));
    CHECK(UnDecorateSymbolNameW(L"?Walk@Diagnostics@@YAHXZ", wide_demangled, 128, name_only));
    CHECK(wide_equal(reinterpret_cast<const u8 *>(wide_demangled), "Diagnostics::Walk"));
    CHECK(!UnDecorateSymbolName(decorated, demangled, 2, name_only));
    return 0;
}

static void frame_init() {
    for (u32 i = 0; i < sizeof(frame); ++i) frame[i] = 0;
    for (u32 i = 0; i < sizeof(context); ++i) unwind_context[i] = context[i];
    write64(frame, 0, read64(context, 0xf8));
    write64(frame, 32, read64(context, 0x98));
    write64(frame, 48, read64(context, 0x98));
    write32(frame, 12, 3);
    write32(frame, 28, 3);
    write32(frame, 44, 3);
    write32(frame, 60, 3);
}
static int walk_stack() {
    frame_init();
    CHECK(!StackWalk64(0x14c, process, thread, frame, unwind_context, 0, 0, 0, 0));
    CHECK(!StackWalk64(amd64, process, thread, nullptr, unwind_context, 0, 0, 0, 0));
    write64(frame, 48, 0x777777);
    CHECK(!StackWalk64(amd64, process, thread, frame, unwind_context, 0, 0, 0, 0));
    frame_init();
    CHECK(SymFunctionTableAccess64(process, read64(context, 0xf8)));
    CHECK(SymFunctionTableAccess64(process, walk));
    CHECK(!SymFunctionTableAccess64(process, 0x777777));
    CHECK(!StackWalk64(amd64, process, thread, frame, unwind_context, 1, 0, 0, 0));
    frame_init();
    const u64 first_rsp = read64(context, 0x98);
    CHECK(StackWalk64(amd64, process, thread, frame, unwind_context, 0, 0, 0, 0));
    const u64 caller = read64(frame, 0);
    expected_return = caller;
    return_slot = read64(frame, 48) - 8;
    CHECK(caller >= walk && caller < walk + 128 && read64(frame, 48) > first_rsp);
    CHECK(read64(unwind_context, 0xf8) == caller && read64(unwind_context, 0x98) == read64(frame, 48));
    u64 displacement = 0;
    symbol_init();
    CHECK(SymFromAddr(process, caller, &displacement, symbol));
    CHECK(read64(symbol, 56) == walk && displacement == caller - walk);
    CHECK(StackWalk64(amd64, process, thread, frame, unwind_context, 0, 0, 0, 0));
    CHECK(SymGetModuleBase64(process, read64(frame, 0)) == exe);
    CHECK(StackWalk64(amd64, process, thread, frame, unwind_context, 0, 0, 0, 0));
    CHECK(SymGetModuleBase64(process, read64(frame, 0)) == exe);
    for (u32 remaining = 0; remaining < 8; ++remaining) {
        if (!StackWalk64(amd64, process, thread, frame, unwind_context, 0, 0, 0, 0)) {
            CHECK(read64(frame, 0) == 0 && read64(unwind_context, 0xf8) == 0);
            return 0;
        }
    }
    return __LINE__;
}

static bool range(u32 offset, u32 size, u32 length) {
    return offset <= length && size <= length - offset;
}
static u32 stream(u32 type, u32 expected_size, u32 length) {
    const u32 directory = read32(dump, 12);
    const u32 count = read32(dump, 8);
    if (count != 5 || !range(directory, 12 * count, length)) return 0;
    for (u32 i = 0; i < count; ++i) {
        const u32 entry = directory + i * 12;
        if (read32(dump, entry) != type) continue;
        const u32 size = read32(dump, entry + 4), rva = read32(dump, entry + 8);
        if (size != expected_size || !range(rva, size, length)) return 0;
        return rva;
    }
    return 0;
}
static int verify_dump(u32 length) {
    CHECK(length >= 32 && read32(dump, 0) == 0x504d444d && read32(dump, 4) == 0xa793);
    CHECK(read32(dump, 8) == 5 && read32(dump, 12) == 32);
    CHECK(read64(dump, 16) == 0 && read64(dump, 24) == 0);
    const u32 system = stream(7, 56, length), modules = stream(4, 4 + 2 * 108, length);
    const u32 threads = stream(3, 52, length), memory = stream(5, 20, length);
    const u32 exception = stream(6, 168, length);
    CHECK(system && modules && threads && memory && exception);
    CHECK(dump[system] == 9 && dump[system + 1] == 0 && dump[system + 6] > 0);
    CHECK(read32(dump, modules) == 2);
    u32 seen = 0;
    for (u32 i = 0; i < 2; ++i) {
        const u32 at = modules + 4 + i * 108;
        const u64 base = read64(dump, at);
        CHECK(base == exe || base == dll);
        seen |= base == exe ? 1u : 2u;
        CHECK(read32(dump, at + 8) == image_size(base));
        CHECK(read32(dump, at + 12) == checksum(base) && read32(dump, at + 16) == timestamp(base));
        const u32 name = read32(dump, at + 20);
        CHECK(range(name, 4, length));
        const u32 bytes = read32(dump, name);
        const char *expected = base == exe ? exe_name : dll_name;
        u32 chars = 0;
        while (expected[chars]) ++chars;
        CHECK(bytes == 2 * chars && range(name + 4, bytes + 2, length));
        CHECK(wide_equal(dump + name + 4, expected));
    }
    CHECK(seen == 3 && read32(dump, threads) == 1);
    CHECK(read32(dump, threads + 4) == GetCurrentThreadId());
    const u64 stack = read64(dump, threads + 28);
    const u32 stack_size = read32(dump, threads + 36), stack_rva = read32(dump, threads + 40);
    const u32 ctx_size = read32(dump, threads + 44), ctx_rva = read32(dump, threads + 48);
    CHECK(stack_size && range(stack_rva, stack_size, length));
    CHECK(stack <= read64(context, 0x98) && read64(context, 0x98) - stack < stack_size);
    CHECK(return_slot >= stack && return_slot - stack <= stack_size - 8);
    CHECK(read64(dump, stack_rva + u32(return_slot - stack)) == expected_return);
    CHECK(ctx_size == sizeof(context) && range(ctx_rva, ctx_size, length));
    CHECK(bytes_equal(dump + ctx_rva, context, ctx_size));
    CHECK(read32(dump, memory) == 1 && read64(dump, memory + 4) == stack);
    CHECK(read32(dump, memory + 12) == stack_size && read32(dump, memory + 16) == stack_rva);
    CHECK(read32(dump, exception) == GetCurrentThreadId());
    CHECK(bytes_equal(dump + exception + 8, exception_record, sizeof(exception_record)));
    CHECK(read32(dump, exception + 160) == sizeof(context));
    const u32 ex_ctx = read32(dump, exception + 164);
    CHECK(range(ex_ctx, sizeof(context), length) && bytes_equal(dump + ex_ctx, context, sizeof(context)));
    return 0;
}
static int write_dump() {
    write32(exception_record, 0, 0xe0424242);
    write64(exception_record, 16, read64(context, 0xf8));
    write32(exception_record, 24, 1);
    write64(exception_record, 32, 0xabc123);
    exception_pointers[0] = reinterpret_cast<u64>(exception_record);
    exception_pointers[1] = reinterpret_cast<u64>(context);
    write32(exception_info, 0, GetCurrentThreadId());
    write64(exception_info, 8, reinterpret_cast<u64>(exception_pointers));
    Handle file = CreateFileA(dump_name, write_access, 0, nullptr, 2, 0x80, 0);
    CHECK(file != invalid_handle && file);
    CHECK(!MiniDumpWriteDump(123, GetCurrentProcessId(), file, 0, exception_info, nullptr, nullptr));
    CHECK(!MiniDumpWriteDump(process, GetCurrentProcessId(), file, 2, exception_info, nullptr, nullptr));
    CHECK(!MiniDumpWriteDump(process, GetCurrentProcessId(), file, 0, reinterpret_cast<void *>(1), nullptr, nullptr));
    CHECK(MiniDumpWriteDump(process, GetCurrentProcessId(), file, 0, exception_info, nullptr, nullptr));
    CHECK(CloseHandle(file));
    CHECK(!MiniDumpWriteDump(process, GetCurrentProcessId(), file, 0, exception_info, nullptr, nullptr));
    file = CreateFileA(dump_name, read_access, 0, nullptr, 3, 0x80, 0);
    CHECK(file != invalid_handle && file);
    CHECK(!MiniDumpWriteDump(process, GetCurrentProcessId(), file, 0, exception_info, nullptr, nullptr));
    const u32 size = GetFileSize(file, nullptr);
    CHECK(size > 0 && size <= sizeof(dump));
    u32 read = 0;
    CHECK(ReadFile(file, dump, size, &read, nullptr) && read == size);
    CHECK(CloseHandle(file));
    return verify_dump(size);
}

static __declspec(noinline) int inspect() {
    RtlCaptureContext(context);
    const int result = walk_stack();
    if (result) return result;
    return write_dump();
}
static __declspec(noinline) int outer(Callback callback) {
    volatile int marker = 111;
    const int result = callback();
    return marker == 111 ? result : 251;
}
static int witness() {
    process = GetCurrentProcess();
    thread = GetCurrentThread();
#ifdef STATIC_PACKAGE
    exe = reinterpret_cast<u64>(__ImageBase);
    walk = reinterpret_cast<u64>(Diagnostics::Walk);
    SetCallback(inspect);
    CHECK(SymInitialize(process, nullptr, 1));
    dll = SymGetModuleBase64(process, walk);
    CHECK(exe && dll && SymCleanup(process));
#else
    exe = GetModuleHandleA(nullptr);
    dll = LoadLibraryA(dll_name);
    CHECK(exe && dll);
    walk = GetProcAddress(dll, decorated);
    const u64 setter = GetProcAddress(dll, "SetCallback");
    CHECK(walk && setter);
    reinterpret_cast<void (*)(Callback)>(setter)(inspect);
#endif
    int result = symbols();
    if (result) return result;
    result = outer(reinterpret_cast<Callback>(walk));
    if (result) return result;
    CHECK(SymCleanup(process) && !SymCleanup(process));
    CHECK(SymInitializeW(process, nullptr, 0));
    CHECK(!SymGetModuleBase64(process, walk));
    CHECK(SymRefreshModuleList(process));
    CHECK(SymGetModuleBase64(process, walk) == dll);
#ifndef STATIC_PACKAGE
    CHECK(FreeLibrary(dll));
    CHECK(SymRefreshModuleList(process));
    CHECK(!SymGetModuleBase64(process, walk));
#endif
    CHECK(SymCleanup(process));
    return 0;
}
extern "C" void entry() { ExitProcess(u32(witness())); }

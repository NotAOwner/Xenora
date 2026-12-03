// SPDX-License-Identifier: GPL-3.0-or-later
// Original executable verifying owned and borrowed VCRUNTIME exception
// message records across a relocated provider DLL.

using u32 = unsigned int;

struct exception_data {
    const char* what;
    bool owned;
};
static_assert(sizeof(exception_data) == 16, "x64 pointer plus bool record");

extern "C" {
__declspec(dllimport) __declspec(noreturn) void ExitProcess(u32);
__declspec(dllimport) void __std_exception_copy(const exception_data*, exception_data*);
__declspec(dllimport) void __std_exception_destroy(exception_data*);
__declspec(dllimport) void ProviderCopyExceptionData(const exception_data*, exception_data*);
__declspec(dllimport) void ProviderDestroyExceptionData(exception_data*);
}

static char owned_source[] = "provider-owned";
static const char borrowed_text[] = "borrowed-message";

static bool text_is(const char* text, const char* expected) {
    if (text == nullptr || expected == nullptr) return text == expected;
    while (*expected != 0) {
        if (*text != *expected) return false;
        ++text;
        ++expected;
    }
    return *text == 0;
}

extern "C" void entry() {
    exception_data source{owned_source, true};
    exception_data first{};
    ProviderCopyExceptionData(&source, &first);
    if (!first.owned || first.what == nullptr || first.what == owned_source) ExitProcess(3);
    if (!text_is(first.what, "provider-owned")) ExitProcess(4);

    // The provider's owned copy is independent: changing the source bytes does
    // not change it, and an executable-side second copy is independent again.
    owned_source[0] = 'X';
    if (!text_is(first.what, "provider-owned")) ExitProcess(5);
    exception_data second{};
    __std_exception_copy(&first, &second);
    if (!second.owned || second.what == nullptr || second.what == first.what) ExitProcess(6);
    *const_cast<char*>(first.what) = 'z';
    if (!text_is(second.what, "provider-owned")) ExitProcess(7);

    ProviderDestroyExceptionData(&first);
    if (first.what != nullptr || first.owned) ExitProcess(8);
    __std_exception_destroy(&second);
    if (second.what != nullptr || second.owned) ExitProcess(9);

    // Borrowed messages keep their pointer and are not released by destroy.
    exception_data borrowed{borrowed_text, false};
    exception_data borrowed_copy{};
    ProviderCopyExceptionData(&borrowed, &borrowed_copy);
    if (borrowed_copy.owned || borrowed_copy.what != borrowed_text) ExitProcess(10);
    ProviderDestroyExceptionData(&borrowed_copy);
    if (!text_is(borrowed_text, "borrowed-message")) ExitProcess(11);

    // Empty input copies as empty unowned storage, and an already empty record
    // can be destroyed again without ownership side effects.
    exception_data empty{nullptr, true};
    exception_data empty_copy{};
    __std_exception_copy(&empty, &empty_copy);
    if (empty_copy.what != nullptr || empty_copy.owned) ExitProcess(12);
    __std_exception_destroy(&empty_copy);
    __std_exception_destroy(&empty_copy);

    ExitProcess(0);
}

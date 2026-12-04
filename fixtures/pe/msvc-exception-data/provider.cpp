// SPDX-License-Identifier: GPL-3.0-or-later
// Original provider DLL invoking the VCRUNTIME exception-data services.

struct exception_data {
    const char* what;
    bool owned;
};
static_assert(sizeof(exception_data) == 16, "x64 pointer plus bool record");

extern "C" {
__declspec(dllimport) void __std_exception_copy(const exception_data*, exception_data*);
__declspec(dllimport) void __std_exception_destroy(exception_data*);
}

extern "C" __declspec(dllexport) void ProviderCopyExceptionData(
    const exception_data* from, exception_data* to) {
    __std_exception_copy(from, to);
}

extern "C" __declspec(dllexport) void ProviderDestroyExceptionData(exception_data* data) {
    __std_exception_destroy(data);
}

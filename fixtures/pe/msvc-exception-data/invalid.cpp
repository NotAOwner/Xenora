// SPDX-License-Identifier: GPL-3.0-or-later
// Negative controls for invalid VCRUNTIME exception-data storage.

using u32 = unsigned int;
struct exception_data {
    const char* what;
    bool owned;
};
extern "C" {
__declspec(dllimport) __declspec(noreturn) void ExitProcess(u32);
__declspec(dllimport) void __std_exception_copy(const exception_data*, exception_data*);
__declspec(dllimport) void __std_exception_destroy(exception_data*);
}
__attribute__((used)) static exception_data record{"x", false};
extern "C" void entry() {
#if defined(SCENARIO_null_copy)
    __std_exception_copy(nullptr, &record);
#elif defined(SCENARIO_same_copy)
    __std_exception_copy(&record, &record);
#elif defined(SCENARIO_null_destroy)
    __std_exception_destroy(nullptr);
#elif defined(SCENARIO_use_after_destroy)
    static char owned_source[] = "release-me";
    exception_data source{owned_source, true};
    exception_data copy{};
    __std_exception_copy(&source, &copy);
    const char* released = copy.what;
    __std_exception_destroy(&copy);
    volatile char byte = *released;
    ExitProcess(byte == 'r' ? 2 : 4);
#else
#error missing invalid scenario
#endif
    ExitProcess(2);
}

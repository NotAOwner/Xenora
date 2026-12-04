// SPDX-License-Identifier: GPL-3.0-or-later
// Original compiler-driven VCRUNTIME pure-virtual dispatch witnesses.

using u32 = unsigned int;
extern "C" {
__declspec(dllimport) __declspec(noreturn) void ExitProcess(u32);
__declspec(dllimport) void _purecall();
__declspec(dllimport) void (*_set_purecall_handler(void (*)()))();
__declspec(dllimport) void (*_get_purecall_handler())();
}

struct Base {
    Base() { hook(); }
    virtual void hook() = 0;
};
struct Derived : Base {
    void hook() override {}
};

static volatile u32 marker;

__attribute__((used)) static void returning_handler() { marker = 1; }
__attribute__((used)) static void exiting_handler() {
    marker = 2;
    ExitProcess(42);
}

__declspec(noinline) static void invoke_pure_virtual() {
    Derived object;
    (void)object;
}

extern "C" void entry() {
#if defined(SCENARIO_default)
    invoke_pure_virtual();
    ExitProcess(10);
#elif defined(SCENARIO_returning)
    if (_get_purecall_handler() != nullptr) ExitProcess(11);
    if (_set_purecall_handler(&returning_handler) != nullptr) ExitProcess(12);
    if (_get_purecall_handler() != &returning_handler) ExitProcess(13);
    invoke_pure_virtual();
    ExitProcess(14);
#elif defined(SCENARIO_explicit_exit)
    if (_set_purecall_handler(&exiting_handler) != nullptr) ExitProcess(15);
    invoke_pure_virtual();
    ExitProcess(16);
#elif defined(SCENARIO_cleared)
    if (_set_purecall_handler(&returning_handler) != nullptr) ExitProcess(17);
    if (_set_purecall_handler(nullptr) != &returning_handler) ExitProcess(18);
    if (_get_purecall_handler() != nullptr) ExitProcess(19);
    invoke_pure_virtual();
    ExitProcess(20);
#else
#error missing purecall scenario
#endif
}

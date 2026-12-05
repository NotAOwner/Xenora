// SPDX-License-Identifier: GPL-3.0-or-later
//
// Original no-CRT witness for `DelayLoadFailureHook` and the delay-load
// `VcppException` (Microsoft Learn: "DelayLoadFailureHook function",
// "Error handling and notification", "Understand the delay load helper
// function"). The image statically imports the hook from
// `api-ms-win-core-delayload-l1-1-0.dll`, so it only starts when Xenora binds
// that export. Its one delayed import names a DLL that is never provisioned:
// the in-image helper forwards to `ResolveDelayLoadedAPI` and passes the
// imported hook as the resolver's documented system failure hook, the same
// wiring `delayimp.lib` uses. The resolver calls that hook, which raises, and
// the `__try`/`__except` filter checks the documented code and `DelayLoadInfo`
// record before accepting it.
//
// Built twice: without `-DUNHANDLED` the filter accepts the exception and the
// guest exits 0 only when every documented field is present; with
// `-DUNHANDLED` nothing handles the raise and Xenora's documented default
// action ends the process with the exception code as its status.

typedef unsigned int u32;
typedef unsigned long long u64;

__declspec(dllimport) __declspec(noreturn) void ExitProcess(u32 status);
__declspec(dllimport) void *DelayLoadFailureHook(const char *dll, const char *proc);
__declspec(dllimport) void *ResolveDelayLoadedAPI(void *parent, const void *descriptor,
                                                  void *failure_dll_hook,
                                                  void *failure_system_hook,
                                                  void **thunk, u32 flags);
__declspec(dllimport) u32 AbsentProc(u32 value);

extern unsigned char __ImageBase;

// The PE32+ delay directory holds eight 32-bit fields.
struct DelayDescriptor {
    u32 attributes;
    u32 dll_name;
    u32 module_handle;
    u32 iat;
    u32 names;
    u32 bound_iat;
    u32 unload_iat;
    u32 timestamp;
};

// The documented DelayLoadProc: the by-name flag first, then the union.
struct DelayLoadProc {
    int by_name;
    u32 padding;
    union {
        const char *name;
        u32 ordinal;
    } value;
};

// The documented DelayLoadInfo, in its published field order.
struct DelayLoadInfo {
    u32 size;
    u32 padding;
    const void *descriptor;
    void **thunk;
    const char *dll;
    struct DelayLoadProc proc;
    void *module;
    void *routine;
    u32 last_error;
    u32 trailing;
};

struct ExceptionRecord {
    u32 code;
    u32 flags;
    struct ExceptionRecord *chained;
    void *address;
    u32 count;
    u32 alignment;
    u64 information[15];
};

struct ExceptionPointers {
    struct ExceptionRecord *record;
    u64 *context;
};

// VcppException(ERROR_SEVERITY_ERROR, ERROR_MOD_NOT_FOUND).
#define VCPP_EXCEPTION_MOD_NOT_FOUND 0xC06D007Eu
#define ERROR_MOD_NOT_FOUND 126u
#define DELAYLOAD_INFO_SIZE 72u

#ifndef UNHANDLED
static int same(const char *left, const char *right) {
    while (*left && *left == *right) {
        ++left;
        ++right;
    }
    return *left == *right;
}

// The first field that differs from the documented contract, so the guest's
// exit status names the failure instead of only reporting that one happened.
static volatile u32 problem;

// Accept the raise, record which documented field is wrong (if any), and let
// the handler body report it. A field-by-field check keeps the evidence
// precise: the guest exits 0 only when every field matched.
static int hook_record(const struct ExceptionPointers *exception) {
    const struct ExceptionRecord *record = exception->record;
    if (record->code != VCPP_EXCEPTION_MOD_NOT_FOUND) {
        problem = 1;
    } else if (record->count != 1) {
        problem = 2;
    } else if (!record->information[0]) {
        problem = 3;
    } else {
        const struct DelayLoadInfo *info =
            (const struct DelayLoadInfo *)(u64)record->information[0];
        if (info->size != DELAYLOAD_INFO_SIZE) {
            problem = 4;
        } else if (!same(info->dll, "xenora_absent.dll")) {
            problem = 5;
        } else if (!info->proc.by_name) {
            problem = 6;
        } else if (!same(info->proc.value.name, "AbsentProc")) {
            problem = 7;
        } else if (info->last_error != ERROR_MOD_NOT_FOUND) {
            problem = 8;
        } else if (info->descriptor) {
            problem = 9;
        } else if (info->thunk) {
            problem = 10;
        } else if (info->module) {
            problem = 11;
        } else if (info->routine) {
            problem = 12;
        }
    }
    return 1;
}
#endif

// The documented helper's calling convention. This fixture's images import by
// name only, so the name table entry is always an IMAGE_IMPORT_BY_NAME. The
// imported hook travels as `ResolveDelayLoadedAPI`'s system failure hook, the
// documented `FailureSystemHook` argument, exactly as `delayimp.lib` passes it:
// the resolver calls it with the DLL and procedure names when binding fails.
void *__delayLoadHelper2(const struct DelayDescriptor *descriptor, void **slot) {
    u64 base = (u64)&__ImageBase;
    if (descriptor->attributes != 1 || descriptor->bound_iat ||
        descriptor->unload_iat || descriptor->timestamp) {
        ExitProcess(30);
    }
    void *address = ResolveDelayLoadedAPI((void *)base, descriptor, 0,
                                          (void *)DelayLoadFailureHook, slot, 0);
    if (address) {
        *slot = address;
        return address;
    }
    // The documented resolver calls the system failure hook, so this image does
    // not come back here. Reaching it would mean the hook was not called.
    ExitProcess(32);
}

void entry(void) {
#ifdef UNHANDLED
    // Nothing handles the raise: Xenora's default action ends the process
    // with 0xC06D007E as its status.
    ExitProcess(AbsentProc(1));
#else
    __try {
        AbsentProc(1);
        ExitProcess(40);
    } __except (hook_record(_exception_info())) {
        ExitProcess(problem);
    }
    ExitProcess(41);
#endif
}

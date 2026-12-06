# Delay-load failure hook

This original, freestanding PE32+ consumer imports `DelayLoadFailureHook` from
`api-ms-win-core-delayload-l1-1-0.dll` as an ordinary import, so the image only
starts when the host binds that export. It also links one `/delayload:` import
from `xenora_absent.dll`, which no run provisions.

The in-image helper follows the documented helper's calling convention. It
forwards the failing thunk to `ResolveDelayLoadedAPI` and passes the imported
hook as the resolver's system failure hook, the documented `FailureSystemHook`
argument, exactly as `delayimp.lib`'s helper does. The resolver calls that hook
with the DLL and procedure names from the delay descriptor's name table, and
the hook raises the documented exception. The image's path from there differs
between the two builds:

| Image | Behavior | Expected guest status |
| --- | --- | --- |
| `delay-failure-caught.exe` | A `__try`/`__except` filter checks `VcppException(ERROR_SEVERITY_ERROR, ERROR_MOD_NOT_FOUND)`, its single information slot and a `DelayLoadInfo` naming the absent DLL and procedure with the documented size, `fImportByName`, `ERROR_MOD_NOT_FOUND` and zeroed descriptor, thunk, module and procedure fields. | 0 when every field matches; 1 to 12 names the first wrong field |
| `delay-failure-unhandled.exe` | Nothing handles the raise, so Xenora's documented default action ends the process with the exception code. | `0xC06D007E` |

The caught image also exercises the callback boundary: the raise starts inside
the resolver service that called the hook, and the dispatcher resumes the walk
at the resolver's guest return address before it searches the guest frames.
The caught image reports the first field that differs through its exit status
instead of continuing the search, so a mismatch fails with a precise status
rather than a bare unhandled exception. A missing binding stops either image
before its entry point. The host maps a guest status to its own process code,
so the CLI witness reads the exact guest status from `--startup-report`.

The structures and constants come from public Microsoft documentation:

- [DelayLoadFailureHook function](https://learn.microsoft.com/en-us/windows/win32/devnotes/delayloadfailurehook)
- [Error handling and notification](https://learn.microsoft.com/en-us/cpp/build/reference/error-handling-and-notification)
- [Understand the delay load helper function](https://learn.microsoft.com/en-us/cpp/build/reference/understanding-the-helper-function)
- [PE format, delay-load import tables](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format#delay-load-import-tables-image-only)

No Windows SDK, CRT, Microsoft `delayimp.lib` or third-party code is used. The
native ARM64 LLVM tools compile and link the images; the scope table's language
handler is imported from `ucrtbase.dll`, as a normal MSVC image does. The build
passes `-funwind-tables` because clang's C mode otherwise omits `.pdata` for a
function without a language handler, while an MSVC image has an unwind entry
for every function; without it the dispatcher cannot walk from the in-image
helper to the scope that catches the raise.

## Reproduce

Run on native Apple Silicon with the repository's LLVM toolchain.

```sh
fixtures/pe/delay-failure-hook/build.sh
CARGO_BUILD_JOBS=2 cargo test --locked -p xenora --test delay_failure_hook
```

`build.sh --check` rebuilds into a scratch directory and compares the bytes
with the committed images.

The stock Microsoft `__delayLoadHelper2` itself is not exercised: this fixture
supplies its own helper with the documented calling convention. Delay unload,
the notification hooks and `ERROR_PROC_NOT_FOUND` synthesis are outside its
evidence.

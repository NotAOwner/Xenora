# Guest DbgHelp diagnostics

The standard Win64 service registry exposes a bounded `dbghelp.dll` subset for
original AMD64 PE32+ programs. It examines the synthetic process's guest virtual
memory and module inventory. It never opens a host process, loads a host DLL,
searches a symbol server or reads a host stack.

## Symbols and modules

`SymInitialize` and `SymInitializeW` start a session for the current guest
process pseudo-handle or an open synthetic process handle. Duplicate
initialization fails. `SymCleanup` ends the session. Session state and the
option mask belong to the `ServicesState` instance. Closed-handle sessions
are pruned before admitting new sessions. The optional search path is validated
as a bounded guest string. When `fInvadeProcess` is false, the module list is
empty until `SymRefreshModuleList`; thereafter queries see resident loaded
images, including DLL load and unload changes. Explicit package startup also
retains the mapped images' names, ranges and export tables for diagnostics.
Built-in service identities and data-file views do not have PE image metadata.

`SymGetModuleBase64`, `SymGetModuleInfo64` and `SymGetModuleInfoW64` report the
actual mapped image base, declared image size, PE header timestamp and checksum,
logical module and image names, and export-symbol availability. The supported
x64 module information structures are 1,680 bytes (ANSI) and 3,264 bytes (wide).
`SymEnumerateModules64` takes a snapshot of the current module list and invokes
the guest callback through the registry's continuation protocol. Callbacks can
re-enter the registry, and returning FALSE ends the enumeration. Its immutable
name buffers live in guest memory for the duration of that enumeration.

`SymFromAddr`, `SymFromAddrW` and `SymFromName` use named, non-forwarded exports
from validated PE tables. For an address the nearest preceding known export in
the same mapped module is returned with its exact displacement and
`SYMFLAG_EXPORT`. This does not establish the function's extent or size.
Symbol names are UTF-8 or UTF-16, with the 88-byte x64 `SYMBOL_INFO` header,
`Name` at byte 84, and a caller-supplied capacity including a terminator.
Invalid or unmapped addresses and insufficient output buffers fail. A module
prefix (`module!symbol`) is supported for `SymFromName`. The standalone entry
executable has no retained export table; explicit package images use the
package graph's validated tables.

`SymGetOptions` and `SymSetOptions` round-trip the instance mask.
`SYMOPT_CASE_INSENSITIVE`, `SYMOPT_UNDNAME` and `SYMOPT_EXACT_SYMBOLS` affect
lookup. Exact-symbol mode suppresses export-only fallback. Deferred loading
and other option bits are retained but have no additional behavior in this
export-only model. `UnDecorateSymbolName` and `UnDecorateSymbolNameW` share the
existing `xenora-import-gen` MSVC parser. Its supported formatting flags are
`UNDNAME_COMPLETE`, `UNDNAME_NAME_ONLY`, removal of leading underscores,
Microsoft keywords, function returns, allocation model/language, this-type
qualifiers, access specifiers, member type and arguments. Unsupported
encodings or flags and short buffers fail explicitly. No PDB, DWARF, source
line or remote symbol support exists.

## AMD64 stack walking

`SymFunctionTableAccess64` returns the guest address of a matching
`RUNTIME_FUNCTION` entry in the registered PE exception directory.
`StackWalk64` uses the real existing x64 `UNWIND_INFO` engine, including
prolog/epilog handling and chained metadata, with the leaf return read from
`[RSP]`. Every unwind stack read must fit the current thread's `NT_TIB` stack
bounds. The current synthetic thread and a live initialized process session
are required. The machine must be `IMAGE_FILE_MACHINE_AMD64` (0x8664), with
flat `ADDRESS64` values; initialize PC and stack from the x64 `CONTEXT` and
set the frame address to the stack pointer (or zero if unused). A nonzero
frame address must lie in the stack. All four custom callback pointers must
be null. Each successful call advances to the caller and updates the supplied
`STACKFRAME64` (264 bytes) and context (1,232 bytes); zero PC or the entry
sentinel marks completion. Invalid nonzero return addresses within the stack
bounds report failure. If the following frame cannot be recovered, the
current valid caller is still returned and its unavailable `AddrReturn` is
zero. Kernel frames, arbitrary thread contexts and custom callbacks remain
outside this subset.

## Guest minidumps

`MiniDumpWriteDump` accepts `MiniDumpNormal` for the current synthetic process
and calling thread. It builds a bounded public MDMP file in memory, then
replaces the contents of an existing writable, synchronous synthetic `C:` file
handle atomically, starting at offset zero and advancing the shared position to
the dump length. Closed, read-only, directory, device, package-overlay and
unsupported file handles fail. A failed validation or quota admission preserves
the previous file and position. User streams, callbacks and other dump types
are refused.

The 32-byte header (`MDMP`, version 0xA793) points to 12-byte stream directory
entries. A normal dump includes:

- `SystemInfoStream`: AMD64 (9) and the configured synthetic processor count
  (1–64); other system fields are zero.
- `ModuleListStream`: mapped PE base, size, checksum, timestamp and guest
  logical image name as a length-prefixed UTF-16 `MINIDUMP_STRING`.
- `ThreadListStream`: the calling guest thread ID and TEB address, an AMD64
  context, and its bounded active stack slice.
- `MemoryListStream`: the same guest stack slice, with a file-relative location.
- `ExceptionStream` when requested: caller-supplied guest `EXCEPTION_POINTERS`,
  validated current thread ID, bounded exception parameters and context.

The stack slice starts at the captured RSP and is limited to 256 KiB and the
current `NT_TIB` bounds. The complete serialized dump is capped at 1 MiB and
must fit the synthetic drive quota. With an exception parameter, thread and
exception streams reference the same injected guest context. Other live
threads, full process memory, host paths and non-guest data are outside this
model.

## Reproduce

```sh
CARGO_BUILD_JOBS=2 cargo test --locked -p xenora-loader --test guest_dbghelp
CARGO_BUILD_JOBS=2 cargo test --locked -p xenora-loader --lib dbghelp
CARGO_BUILD_JOBS=2 cargo test --locked -p xenora-loader --lib synthetic_dump
CARGO_BUILD_JOBS=2 cargo test --locked -p xenora-loader --lib exceptions
cargo test --locked -p xenora-import-gen
```

The witness builds an original freestanding executable and companion C++ DLL
with native ARM64 Clang and LLD. It exercises real compiler-emitted `.pdata`
frames, export addresses, callback reentrancy, ANSI/wide output, demangling,
negative inputs and a guest `CreateFile`/`MiniDumpWriteDump`/`ReadFile`
round-trip. The test runs provisioned DLL loading through both guest CPU
engines and also checks the explicitly linked package on the DBT. The guest
compares recorded modules with their own mapped PE headers, locates every
required MDMP stream using the directory, and compares the injected context and
exception record byte for byte. The host additionally checks the VFS file's
signature, version, stream types and ranges.

Public layout references:

- [SYMBOL_INFO](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/ns-dbghelp-symbol_info) and [SYMBOL_INFOW](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/ns-dbghelp-symbol_infow)
- [IMAGEHLP_MODULE64](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/ns-dbghelp-imagehlp_module64) and [IMAGEHLP_MODULEW64](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/ns-dbghelp-imagehlp_modulew64)
- [SymSetOptions](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/nf-dbghelp-symsetoptions) and [UnDecorateSymbolName](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/nf-dbghelp-undecoratesymbolname)
- [StackWalk64](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/nf-dbghelp-stackwalk64) and [STACKFRAME64](https://learn.microsoft.com/en-us/windows/win32/api/dbghelp/ns-dbghelp-stackframe64)
- [MiniDumpWriteDump](https://learn.microsoft.com/en-us/windows/win32/api/minidumpapiset/nf-minidumpapiset-minidumpwritedump), [MINIDUMP_HEADER](https://learn.microsoft.com/en-us/windows/win32/api/minidumpapiset/ns-minidumpapiset-minidump_header), [MINIDUMP_MODULE](https://learn.microsoft.com/en-us/windows/win32/api/minidumpapiset/ns-minidumpapiset-minidump_module), [MINIDUMP_THREAD](https://learn.microsoft.com/en-us/windows/win32/api/minidumpapiset/ns-minidumpapiset-minidump_thread), and [MINIDUMP_EXCEPTION_STREAM](https://learn.microsoft.com/en-us/windows/win32/api/minidumpapiset/ns-minidumpapiset-minidump_exception_stream)

Windows and Xbox runtime behavior, debugger-tool interoperability, PDB/DWARF
and commercial game execution remain unverified. Independent maintainer
acceptance remains pending.

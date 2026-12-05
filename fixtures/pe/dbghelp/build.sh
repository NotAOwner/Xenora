#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
out=${1:?usage: build.sh OUTPUT_DIRECTORY}
mkdir -p "$out/static"
out=$(CDPATH= cd -- "$out" && pwd)
clang=${CLANG:-$(xcrun --find clang++)}
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
test "$(uname -m)" = arm64
for tool in "$clang" "$linker"; do
    file -L "$tool"
    lipo -archs "$tool"
    lipo "$tool" -verify_arch arm64
    otool -L "$tool"
done
compile() {
    arch -arm64 "$clang" --target=x86_64-pc-windows-msvc -std=c++17 -O1 -Wall -Wextra -Werror \
        -ffreestanding -fno-builtin -fno-rtti -fno-exceptions -fno-stack-protector \
        -fno-vectorize -fno-slp-vectorize -fno-optimize-sibling-calls -funwind-tables "$@"
}
link() {
    case "${linker##*/}" in
        rust-lld) arch -arm64 "$linker" -flavor link "$@" ;;
        *) arch -arm64 "$linker" "$@" ;;
    esac
}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-dbghelp.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"
printf '%s\n' 'LIBRARY kernel32.dll' EXPORTS ExitProcess LoadLibraryA GetProcAddress \
    FreeLibrary GetModuleHandleA GetCurrentProcess GetCurrentProcessId GetCurrentThread \
    GetCurrentThreadId GetLastError RtlCaptureContext CreateFileA ReadFile GetFileSize CloseHandle > kernel32.def
printf '%s\n' 'LIBRARY dbghelp.dll' EXPORTS SymInitialize SymInitializeW SymCleanup SymGetOptions \
    SymSetOptions SymRefreshModuleList SymGetModuleBase64 SymGetModuleInfo64 SymGetModuleInfoW64 \
    SymEnumerateModules64 SymFromAddr SymFromAddrW SymFromName UnDecorateSymbolName \
    UnDecorateSymbolNameW SymFunctionTableAccess64 StackWalk64 MiniDumpWriteDump > dbghelp.def
link /lib /def:kernel32.def /machine:x64 /out:kernel32.lib
link /lib /def:dbghelp.def /machine:x64 /out:dbghelp.lib
compile -c "$here/provider.cpp" -o provider.obj
compile -c "$here/entry.cpp" -o entry.obj
link /dll /noentry /nodefaultlib /timestamp:123456789 /machine:x64 /base:0x150100000 \
    "/out:$out/xenora_diagnostics.dll" /implib:provider.lib provider.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:123456788 /machine:x64 /base:0x150000000 \
    "/out:$out/dbghelp.exe" entry.obj kernel32.lib dbghelp.lib
compile -DSTATIC_PACKAGE -c "$here/entry.cpp" -o static.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:123456788 /machine:x64 /base:0x150000000 \
    "/out:$out/static/dbghelp.exe" static.obj kernel32.lib dbghelp.lib provider.lib

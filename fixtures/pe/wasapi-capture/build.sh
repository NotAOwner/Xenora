#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
clang=${CLANG:-/opt/homebrew/opt/llvm/bin/clang}
if [ -z "${CLANG:-}" ] && [ ! -x "$clang" ]; then
    clang=$(xcrun --find clang)
fi
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
for tool in "$clang" "$linker"; do
    [ -x "$tool" ] && lipo "$tool" -verify_arch arm64 || {
        echo "Native ARM64 tool required: $tool" >&2
        exit 1
    }
done
link() {
    case "${linker##*/}" in
        rust-lld) arch -arm64 "$linker" -flavor link "$@" ;;
        *) arch -arm64 "$linker" "$@" ;;
    esac
}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-wasapi-capture.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"
printf 'LIBRARY kernel32.dll\nEXPORTS\n    ExitProcess\n    Sleep\n    CreateEventW\n    CreateSemaphoreW\n    CloseHandle\n    WaitForSingleObject\n    CreateThread\n    GetExitCodeThread\n    QueryPerformanceCounter\n' > kernel32.def
printf 'LIBRARY ole32.dll\nEXPORTS\n    CoInitializeEx\n    CoUninitialize\n    CoCreateInstance\n    CoTaskMemFree\n' > ole32.def
link /lib /def:kernel32.def /machine:x64 /out:kernel32.lib
link /lib /def:ole32.def /machine:x64 /out:ole32.lib
arch -arm64 "$clang" --target=x86_64-pc-windows-msvc -std=c17 -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize -fno-slp-vectorize \
    -c "$here/entry.c" -o entry.obj
arch -arm64 "$clang" --target=x86_64-pc-windows-msvc -std=c17 -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -c "$here/../xaudio2-fltused.c" -o support.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    /out:wasapi-capture.exe entry.obj support.obj kernel32.lib ole32.lib
if [ "${1:-}" = --check ]; then
    cmp wasapi-capture.exe "$here/wasapi-capture.exe"
    printf 'WASAPI capture PE matches the committed image\n'
else
    install -m 0644 wasapi-capture.exe "$here/wasapi-capture.exe"
fi

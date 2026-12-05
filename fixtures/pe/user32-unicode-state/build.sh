#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build the original USER32 Unicode window-state fixture with native clang/LLD.
# No Windows SDK is needed: the import libraries come from the documented
# export names alone. The image base matches the loader test layout.
set -eu

usage() {
    echo "usage: $0 [--check]" >&2
    exit 2
}

case $# in
    0) check=false ;;
    1) [ "$1" = --check ] || usage; check=true ;;
    *) usage ;;
esac

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
native_check=$here/../../../scripts/check-native-tool.sh
clang=${CLANG:-/opt/homebrew/opt/llvm/bin/clang}
if [ -z "${CLANG:-}" ] && [ ! -x "$clang" ]; then
    clang=$(command -v clang)
fi
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
for tool in "$clang" "$linker"; do
    sh "$native_check" "$tool"
done
link() {
    case "${linker##*/}" in
        rust-lld) arch -arm64 "$linker" -flavor link "$@" ;;
        *) arch -arm64 "$linker" "$@" ;;
    esac
}

scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-user32-unicode-state.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"

import_library() {
    module=$1
    shift
    {
        printf 'LIBRARY %s.dll\nEXPORTS\n' "$module"
        printf '    %s\n' "$@"
    } > "$module.def"
    link /lib "/def:$module.def" /machine:x64 "/out:$module.lib"
}

import_library user32 RegisterClassExW UnregisterClassW CreateWindowExW \
    DefWindowProcW GetMessageA GetMessageW PeekMessageW TranslateMessage DispatchMessageW \
    SendMessageW PostQuitMessage SetWindowLongPtrW GetWindowLongPtrW \
    SetWindowLongW GetWindowLongW GetClientRect GetWindowRect AdjustWindowRect \
    AdjustWindowRectEx MoveWindow SetWindowPos GetSystemMetrics GetDpiForWindow \
    MonitorFromWindow GetMonitorInfoW SetTimer KillTimer DestroyWindow ShowWindow \
    IsWindowVisible
import_library kernel32 CreateThread CreateEventW SetEvent WaitForSingleObject \
    CloseHandle GetLastError SetLastError Sleep ExitProcess

arch -arm64 "$clang" --target=x86_64-pc-windows-msvc -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize -fno-slp-vectorize \
    -c "$here/entry.c" -o guest.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    /base:0x150000000 /out:user32-unicode-state.exe guest.obj user32.lib kernel32.lib

if "$check"; then
    cmp user32-unicode-state.exe "$here/user32-unicode-state.exe"
else
    install -m 0644 user32-unicode-state.exe "$here/user32-unicode-state.exe"
fi

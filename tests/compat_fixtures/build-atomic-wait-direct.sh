#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
out=${1:-"$here/../../artifacts/atomic-wait-direct"}
mkdir -p "$out"
out=$(CDPATH= cd -- "$out" && pwd)

clang=${CLANG:-$(xcrun --find clang)}
linker=$(sh "$here/../../scripts/find-win64-linker.sh")
for tool in "$clang" "$linker"; do
    case "$(file -bL "$tool")" in
        *arm64*) ;;
        *) echo "Expected a native ARM64 tool: $tool" >&2; exit 1 ;;
    esac
    lipo "$tool" -verify_arch arm64
done

link() {
    case "${linker##*/}" in
        rust-lld) "$linker" -flavor link "$@" ;;
        *) "$linker" "$@" ;;
    esac
}

temp=$(mktemp -d "${TMPDIR:-/tmp}/xenora-atomic-wait-direct.XXXXXX")
trap 'rm -rf "$temp"' EXIT
cd "$temp"
cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
    CreateEventW
    SetEvent
    CreateThread
    WaitForSingleObject
    GetExitCodeThread
    CloseHandle
    GetLastError
    Sleep
    ExitProcess
DEF
cat > address_wait.def <<'DEF'
LIBRARY api-ms-win-core-synch-l1-2-0.dll
EXPORTS
    WaitOnAddress
DEF
cat > atomic_wait.def <<'DEF'
LIBRARY msvcp140_atomic_wait.dll
EXPORTS
    __std_atomic_wait_direct
    __std_atomic_notify_one_direct
    __std_atomic_notify_all_direct
    __std_execution_wait_on_uchar
    __std_execution_wake_by_address_all
DEF
for module in kernel32 address_wait atomic_wait; do
    link /lib "/def:$module.def" /machine:x64 "/out:$module.lib"
done
"$clang" --target=x86_64-pc-windows-msvc -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize -fno-slp-vectorize \
    -c "$here/atomic_wait_direct.c" -o guest.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    "/out:$out/atomic-wait-direct.exe" guest.obj kernel32.lib address_wait.lib atomic_wait.lib
link /entry:unscheduled_entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    "/out:$out/atomic-wait-direct-unscheduled.exe" guest.obj kernel32.lib address_wait.lib atomic_wait.lib

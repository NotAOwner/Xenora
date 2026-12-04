#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build the original Microsoft x64 ABI caller for the process-wide locale
# facet identifier counter. The fixture is compiled by the native ARM64 LLVM
# toolchain into a freestanding x86-64 PE32+ image; no host Windows library is
# involved.
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
clang=${CLANG:-/opt/homebrew/opt/llvm/bin/clang}
linker=${LLD_LINK:-$(sh "$root/scripts/find-win64-linker.sh")}
for tool in "$clang" "$linker"; do
    case "$(file -bL "$tool")" in
        *arm64*) ;;
        *) echo "Expected a native ARM64 tool: $tool" >&2; exit 1 ;;
    esac
    if ! lipo "$tool" -verify_arch arm64; then
        echo "Expected a native ARM64 tool: $tool" >&2; exit 1
    fi
done
link() {
    case "${linker##*/}" in
        rust-lld) "$linker" -flavor link "$@" ;;
        *) "$linker" "$@" ;;
    esac
}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-locale-facet-ids.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"

printf 'LIBRARY msvcp140.dll\nEXPORTS\n ?_Id_cnt@id@locale@std@@0HA DATA\n ??Bid@locale@std@@QEAA_KXZ\n' > msvcp.def
printf 'LIBRARY kernel32.dll\nEXPORTS\n ExitProcess\n' > kernel.def
for lib in msvcp kernel; do
    link /lib "/def:$lib.def" /machine:x64 "/out:$lib.lib"
done

flags="--target=x86_64-pc-windows-msvc -x c++ -std=c++20 -O1 -Wall -Wextra -Werror -ffreestanding -fno-builtin -fno-exceptions -fno-rtti -fno-stack-protector -fno-vectorize -fno-slp-vectorize"
"$clang" $flags -c "$here/msvc-locale-facet-ids.cpp" -o guest.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 "/out:guest.exe" \
    guest.obj msvcp.lib kernel.lib

if [ "${1:-}" = --check ]; then
    cmp guest.exe "$here/msvc-locale-facet-ids.exe"
else
    install -m 0644 guest.exe "$here/msvc-locale-facet-ids.exe"
fi

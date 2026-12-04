#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build the original GameInput ABI witness with native ARM64 clang and lld.
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
out=${1:-"$here/gameinput_readings.exe"}
case "$out" in
    /*) ;;
    *) out="$PWD/$out" ;;
esac
clang=${CLANG:-/opt/homebrew/opt/llvm/bin/clang}
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
for tool in "$clang" "$linker"; do
    case "$(file -bL "$tool")" in
        *arm64*) ;;
        *) echo "Expected a native ARM64 tool: $tool" >&2; exit 1 ;;
    esac
done
link() {
    case "${linker##*/}" in
        rust-lld) "$linker" -flavor link "$@" ;;
        *) "$linker" "$@" ;;
    esac
}
temp=$(mktemp -d "${TMPDIR:-/tmp}/xenora-gameinput.XXXXXX")
trap 'rm -rf "$temp"' EXIT
cd "$temp"
cat > gameinput.def <<'DEF'
LIBRARY gameinput.dll
EXPORTS
    GameInputCreate
DEF
cat > xenora_gameinput_fixture.def <<'DEF'
LIBRARY xenora_gameinput_fixture.dll
EXPORTS
    XenoraGameInputFixturePublish
DEF
cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
    ExitProcess
DEF
for module in gameinput xenora_gameinput_fixture kernel32; do
    link /lib "/def:$module.def" /machine:x64 "/out:$module.lib"
done
"$clang" --target=x86_64-pc-windows-msvc -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize -fno-slp-vectorize \
    -c "$here/gameinput_readings.c" -o guest.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    "/out:$out" guest.obj gameinput.lib xenora_gameinput_fixture.lib kernel32.lib

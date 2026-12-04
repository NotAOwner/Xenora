#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
out=${1:?usage: build.sh OUTPUT_DIRECTORY}
mkdir -p "$out"
out=$(cd -- "$out" && pwd)
clang=${CLANG:-$(xcrun --find clang++)}
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
test "$(uname -m)" = arm64
for tool in "$clang" "$linker"; do
    file -L "$tool"; lipo -archs "$tool"; lipo "$tool" -verify_arch arm64; otool -L "$tool"
done
link() { case "${linker##*/}" in rust-lld) "$linker" -flavor link "$@" ;; *) "$linker" "$@" ;; esac }
compile() {
    "$clang" --target=x86_64-pc-windows-msvc -std=c++20 -O1 -Wall -Wextra -Werror \
        -Wno-call-to-pure-virtual-from-ctor-dtor -ffreestanding -fno-builtin \
        -fno-stack-protector -fno-rtti -fexceptions -fcxx-exceptions "$@"
}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-purecall.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"
cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
    ExitProcess
DEF
cat > vcruntime140.def <<'DEF'
LIBRARY vcruntime140.dll
EXPORTS
    _purecall
    _set_purecall_handler
    _get_purecall_handler
DEF
for library in kernel32 vcruntime140; do link /lib /machine:x64 "/def:$library.def" "/out:$library.lib"; done
for scenario in default returning explicit_exit cleared; do
    compile "-DSCENARIO_$scenario" -c "$here/guest.cpp" -o "$scenario.obj"
    link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
        "/out:$out/purecall-$scenario.exe" "$scenario.obj" kernel32.lib vcruntime140.lib
done

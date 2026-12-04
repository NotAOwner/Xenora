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
        -ffreestanding -fno-builtin -fno-stack-protector -fno-rtti \
        -fexceptions -fcxx-exceptions "$@"
}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-exception-data.XXXXXX")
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
    __std_exception_copy
    __std_exception_destroy
DEF
for library in kernel32 vcruntime140; do link /lib /machine:x64 "/def:$library.def" "/out:$library.lib"; done
compile -c "$here/provider.cpp" -o provider.obj
link /dll /noentry /nodefaultlib /timestamp:0 /machine:x64 \
    "/out:$out/xenora_exception_data_provider.dll" /implib:provider.lib provider.obj vcruntime140.lib
compile -c "$here/entry.cpp" -o entry.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    "/out:$out/msvc-exception-data.exe" entry.obj provider.lib kernel32.lib vcruntime140.lib
for scenario in null_copy same_copy null_destroy use_after_destroy; do
    compile "-DSCENARIO_$scenario" -c "$here/invalid.cpp" -o "$scenario.obj"
    link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
        "/out:$out/invalid-$scenario.exe" "$scenario.obj" kernel32.lib vcruntime140.lib
done

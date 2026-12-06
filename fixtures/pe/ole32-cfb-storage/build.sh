#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
case ${1:-} in
    --check) check=true; out=$here ;;
    '') check=false; out=$here ;;
    *) check=false; mkdir -p "$1"; out=$(cd "$1" && pwd) ;;
esac
clang=${CLANG:-$(xcrun --find clang)}
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
test "$(uname -m)" = arm64
for tool in "$clang" "$linker"; do
    file -L "$tool"
    lipo -archs "$tool"
    lipo "$tool" -verify_arch arm64
    otool -L "$tool"
done
link() {
    case "${linker##*/}" in
        rust-lld) arch -arm64 "$linker" -flavor link "$@" ;;
        *) arch -arm64 "$linker" "$@" ;;
    esac
}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-ole-storage.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"
cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
    ExitProcess
    CreateFileW
    ReadFile
    WriteFile
    CloseHandle
DEF
cat > ole32.def <<'DEF'
LIBRARY ole32.dll
EXPORTS
    CoTaskMemFree
    StgCreateDocfile
    StgOpenStorage
    StgCreateStorageEx
    StgOpenStorageEx
    StgIsStorageFile
    StgIsStorageILockBytes
    StgCreateDocfileOnILockBytes
    StgOpenStorageOnILockBytes
    CreateILockBytesOnHGlobal
    GetHGlobalFromILockBytes
    WriteClassStg
    ReadClassStg
DEF
for library in kernel32 ole32; do
    link /lib /machine:x64 "/def:$library.def" "/out:$library.lib"
done
arch -arm64 "$clang" --target=x86_64-pc-windows-msvc -std=c17 -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize -fno-slp-vectorize \
    -mno-stack-arg-probe -c "$here/witness.c" -o witness.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    /out:witness.exe witness.obj kernel32.lib ole32.lib
if "$check"; then
    cmp witness.exe "$out/witness.exe"
else
    install -m 0644 witness.exe "$out/witness.exe"
fi

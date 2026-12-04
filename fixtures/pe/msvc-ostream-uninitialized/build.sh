#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Usage: fixtures/pe/msvc-ostream-uninitialized/build.sh OUTPUT_DIRECTORY
# Original guests for the bounded Microsoft x64 non-adding
# `basic_ostream(_Uninitialized, bool)` constructors and the `unsigned short`
# specialization. CLANG may select another native ARM64 compiler.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
outdir=${1:?usage: build.sh OUTPUT_DIRECTORY}
mkdir -p "$outdir"
outdir=$(cd -- "$outdir" && pwd)
clang=${CLANG:-$(xcrun --find clang)}
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
test "$(uname -m)" = arm64
for tool in "$clang" "$linker"; do
    lipo "$tool" -verify_arch arm64
done

link() {
    case "${linker##*/}" in
        rust-lld) "$linker" -flavor link "$@" ;;
        *) "$linker" "$@" ;;
    esac
}

compile() {
    "$clang" --target=x86_64-pc-windows-msvc -O1 -Wall -Wextra -Werror \
        -std=c++17 -ffreestanding -fno-exceptions -fno-rtti -fno-builtin \
        -fno-stack-protector -fno-vectorize -fno-slp-vectorize -I "$here" "$@"
}

scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-ostream-uninitialized.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"

# Only the symbols these guests may reach. The deleting destructor is not an
# import: callers reach it through the synthesized virtual table.
cat > msvcp.def <<'DEF'
LIBRARY msvcp140.dll
EXPORTS
    ??0?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAA@W4_Uninitialized@1@_N@Z
    ??0?$basic_ostream@_WU?$char_traits@_W@std@@@std@@QEAA@W4_Uninitialized@1@_N@Z
    ??0?$basic_ostream@GU?$char_traits@G@std@@@std@@QEAA@W4_Uninitialized@1@_N@Z
    ??0?$basic_ostream@GU?$char_traits@G@std@@@std@@QEAA@PEAV?$basic_streambuf@GU?$char_traits@G@std@@@1@_N@Z
    ??1?$basic_ostream@DU?$char_traits@D@std@@@std@@UEAA@XZ
    ??1?$basic_ostream@_WU?$char_traits@_W@std@@@std@@UEAA@XZ
    ??1?$basic_ostream@GU?$char_traits@G@std@@@std@@UEAA@XZ
    ??_D?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAXXZ
    ??_D?$basic_ostream@_WU?$char_traits@_W@std@@@std@@QEAAXXZ
    ??_D?$basic_ostream@GU?$char_traits@G@std@@@std@@QEAAXXZ
    ??_8?$basic_ostream@DU?$char_traits@D@std@@@std@@7B@ DATA
    ??_8?$basic_ostream@_WU?$char_traits@_W@std@@@std@@7B@ DATA
    ??_8?$basic_ostream@GU?$char_traits@G@std@@@std@@7B@ DATA
    ??0?$basic_ios@DU?$char_traits@D@std@@@std@@IEAA@XZ
    ??1?$basic_ios@DU?$char_traits@D@std@@@std@@UEAA@XZ
DEF
cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
    ExitProcess
DEF
for module in msvcp kernel32; do
    link /lib "/def:$module.def" /machine:x64 "/out:$module.lib"
done

compile -c "$here/guest.cpp" -o guest.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    "/out:$outdir/ostream-uninitialized.exe" guest.obj msvcp.lib kernel32.lib

compile -c "$here/controls.cpp" -o controls.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    "/out:$outdir/ostream-uninitialized-ADDIT.exe" controls.obj msvcp.lib kernel32.lib

chmod 644 "$outdir/ostream-uninitialized.exe" "$outdir/ostream-uninitialized-ADDIT.exe"

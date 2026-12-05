#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Assemble the original gfx1030 shader and build the freestanding PE with
# native ARM64 LLVM tools. No Windows SDK or guest executable is run here.
set -eu

case $# in
    0) check=false ;;
    1) [ "$1" = --check ] || exit 2; check=true ;;
    *) exit 2 ;;
esac

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
llvm_bin=${LLVM_BIN:-/opt/homebrew/opt/llvm/bin}
clang=${CLANG:-$llvm_bin/clang}
linker=$(sh "$root/scripts/find-win64-linker.sh")
for tool in "$clang" "$linker" "$llvm_bin/llvm-mc" "$llvm_bin/llvm-objcopy"; do
    sh "$root/scripts/check-native-tool.sh" "$tool"
done

link() {
    case "${linker##*/}" in
        rust-lld) arch -arm64 "$linker" -flavor link "$@" ;;
        *) arch -arm64 "$linker" "$@" ;;
    esac
}

scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-guest-compute.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"

arch -arm64 "$llvm_bin/llvm-mc" -triple=amdgcn-amd-amdhsa -mcpu=gfx1030 \
    -mattr=+wavefrontsize32 -filetype=obj "$root/fixtures/rdna2/guest-compute-dispatch.s" -o shader.o
arch -arm64 "$llvm_bin/llvm-objcopy" -O binary --only-section=.text shader.o shader.bin
arch -arm64 "$llvm_bin/llvm-mc" -triple=amdgcn-amd-amdhsa -mcpu=gfx1030 \
    -mattr=+wavefrontsize32 -filetype=obj "$root/fixtures/rdna2/guest-compute-lds.s" -o lds.o
arch -arm64 "$llvm_bin/llvm-objcopy" -O binary --only-section=.text lds.o lds.bin

emit_header() {
    printf 'static const u8 %s[] = {\n' "$1"
    od -An -v -t x1 "$2" | sed -E 's/([0-9a-f]{2})/0x\1,/g'
    printf '};\n'
}
{
    emit_header shader_code shader.bin
    emit_header graphics_code "$root/fixtures/rdna2/x9-constant-vs.bin"
} > guest-compute-shaders.h

cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
    ExitProcess
DEF
{
    echo "LIBRARY xenora_graphics.dll"
    echo "EXPORTS"
    sed -n 's/^IMPORT u32 \(Xenora[A-Za-z0-9]*\)(.*/    \1/p' "$here/guest-compute-dispatch.c"
} > xenora_graphics.def
for module in kernel32 xenora_graphics; do
    link /lib "/def:$module.def" /machine:x64 "/out:$module.lib"
done

arch -arm64 "$clang" --target=x86_64-pc-windows-msvc -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize -fno-slp-vectorize \
    -I "$scratch" -c "$here/guest-compute-dispatch.c" -o guest.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    /out:guest-compute-dispatch.exe guest.obj kernel32.lib xenora_graphics.lib

if "$check"; then
    cmp shader.bin "$root/fixtures/rdna2/guest-compute-dispatch.bin"
    cmp lds.bin "$root/fixtures/rdna2/guest-compute-lds.bin"
    cmp guest-compute-dispatch.exe "$here/guest-compute-dispatch.exe"
else
    install -m 0644 shader.bin "$root/fixtures/rdna2/guest-compute-dispatch.bin"
    install -m 0644 lds.bin "$root/fixtures/rdna2/guest-compute-lds.bin"
    install -m 0644 guest-compute-dispatch.exe "$here/guest-compute-dispatch.exe"
fi

#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build the delay-load failure-hook witness from consumer.c. Two images share
# the source: the caught variant accepts the documented VcppException in a
# `__try`/`__except` filter, and the unhandled variant lets Xenora's default
# action end the process with the exception code as its status.
#
#   build.sh [output directory]        write the images (default: this folder)
#   build.sh --check [directory]       compare a rebuild with the committed images
#
# The native ARM64 LLVM toolchain compiles x86-64 guest images; no Windows SDK,
# CRT, Microsoft delayimp.lib or third-party code is used.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
check=false
case ${1:-} in
    --check) check=true; shift ;;
esac
outdir=${1:-"$here"}
mkdir -p "$outdir"
outdir=$(CDPATH= cd -- "$outdir" && pwd)

clang=${CLANG:-/opt/homebrew/opt/llvm/bin/clang}
if [ -z "${CLANG:-}" ] && [ ! -x "$clang" ]; then
    clang=$(command -v clang)
fi
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
for tool in "$clang" "$linker"; do
    case "$(file -bL "$tool")" in
        *arm64*) ;;
        *) echo "Expected native ARM64 tool: $tool" >&2; exit 1 ;;
    esac
    lipo "$tool" -verify_arch arm64
done

link() {
    case ${linker##*/} in
        rust-lld) "$linker" -flavor link "$@" ;;
        *) "$linker" "$@" ;;
    esac
}

scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-delay-failure-hook.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"

cat > absent.def <<'DEF'
LIBRARY xenora_absent.dll
EXPORTS
    AbsentProc
DEF
cat > delayed.def <<'DEF'
LIBRARY api-ms-win-core-delayload-l1-1-0.dll
EXPORTS
    DelayLoadFailureHook
DEF
cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
    ExitProcess
    ResolveDelayLoadedAPI
DEF
# The scope table of the caught variant names the language handler.
cat > ucrtbase.def <<'DEF'
LIBRARY ucrtbase.dll
EXPORTS
    __C_specific_handler
DEF
link /lib /machine:x64 /def:absent.def /out:absent.lib
link /lib /machine:x64 /def:delayed.def /out:delayed.lib
link /lib /machine:x64 /def:kernel32.def /out:kernel32.lib
link /lib /machine:x64 /def:ucrtbase.def /out:ucrtbase.lib

# clang's C mode omits .pdata for functions without a language handler;
# -funwind-tables gives every function the unwind entry an MSVC image has, so
# the dispatcher can walk from the helper to the scope that catches the raise.
flags="--target=x86_64-pc-windows-msvc -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize \
    -fno-slp-vectorize -funwind-tables"
"$clang" $flags -c "$here/consumer.c" -o caught.obj
"$clang" $flags -DUNHANDLED -c "$here/consumer.c" -o unhandled.obj

for variant in caught unhandled; do
    link /entry:entry /subsystem:console /nodefaultlib /dynamicbase /timestamp:0 \
        /machine:x64 /delayload:xenora_absent.dll "/out:delay-failure-$variant.exe" \
        "$variant.obj" absent.lib delayed.lib kernel32.lib ucrtbase.lib
    chmod 644 "delay-failure-$variant.exe"
done

for image in delay-failure-caught.exe delay-failure-unhandled.exe; do
    if $check; then
        cmp "$image" "$here/$image"
    else
        install -m 0644 "$image" "$outdir/$image"
    fi
done

#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
clang=${CLANG:-/opt/homebrew/opt/llvm/bin/clang}
if [ -z "${CLANG:-}" ] && [ ! -x "$clang" ]; then
    clang=$(xcrun --find clang)
fi
linker=$(sh "$here/../../../scripts/find-win64-linker.sh")
for tool in "$clang" "$linker"; do
    lipo "$tool" -verify_arch arm64
done
link() {
    case "${linker##*/}" in
        rust-lld) arch -arm64 "$linker" -flavor link "$@" ;;
        *) arch -arm64 "$linker" "$@" ;;
    esac
}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/xenora-nls-unicode.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"
cat > normaliz.def <<'DEF'
LIBRARY normaliz.dll
EXPORTS
NormalizeString
IsNormalizedString
IdnToAscii
IdnToUnicode
IdnToNameprepUnicode
DEF
cat > kernel32.def <<'DEF'
LIBRARY kernel32.dll
EXPORTS
ExitProcess
GetLastError
GetModuleHandleW
GetProcAddress
CompareStringEx
CompareStringOrdinal
LCMapStringEx
FoldStringW
GetStringTypeW
LocaleNameToLCID
LCIDToLocaleName
ResolveLocaleName
IsValidLocaleName
GetLocaleInfoEx
GetNumberFormatEx
GetNumberFormatW
GetCurrencyFormatEx
GetCurrencyFormatW
GetDateFormatEx
GetCalendarInfoEx
EnumDynamicTimeZoneInformation
GetTimeZoneInformationForYear
GetTimeZoneInformation
GetDynamicTimeZoneInformation
SetTimeZoneInformation
SetDynamicTimeZoneInformation
SystemTimeToTzSpecificLocalTime
SystemTimeToTzSpecificLocalTimeEx
TzSpecificLocalTimeToSystemTime
TzSpecificLocalTimeToSystemTimeEx
DEF
for module in normaliz kernel32; do
    link /lib "/def:$module.def" /machine:x64 "/out:$module.lib"
done
arch -arm64 "$clang" --target=x86_64-pc-windows-msvc -std=c17 -O1 -Wall -Wextra -Werror \
    -ffreestanding -fno-builtin -fno-stack-protector -fno-vectorize -fno-slp-vectorize \
    -c "$here/entry.c" -o entry.obj
link /entry:entry /subsystem:console /nodefaultlib /timestamp:0 /machine:x64 \
    /out:nls-unicode-idna.exe entry.obj normaliz.lib kernel32.lib
case "${1:-}" in
    --check) cmp nls-unicode-idna.exe "$here/nls-unicode-idna.exe" ;;
    "") install -m 0644 nls-unicode-idna.exe "$here/nls-unicode-idna.exe" ;;
    *) echo "Usage: $0 [--check]" >&2; exit 2 ;;
esac

// SPDX-License-Identifier: GPL-3.0-or-later
// Raw control: the default `_Addit` argument is true, so the non-adding body
// reaches `ios_base::_Addstd`. Xenora refuses that standard-stream registration
// branch before mutating the object; this guest must stop with the runtime
// limit instead of returning normally.
#include "ostream.hpp"

void entry() {
    std::ostream stream(std::_Noinit);
    (void)stream;
    ExitProcess(0);
}

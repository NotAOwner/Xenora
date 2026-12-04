// SPDX-License-Identifier: GPL-3.0-or-later

//! Coverage for the `basic_ostream(_Uninitialized, bool)` constructors and the
//! `unsigned short` specialization.
//!
//! The expected values come from the pinned public Microsoft STL sources at
//! commit `0cabaf3c7e0a73fe3040aabce40cd8833e80392b`:
//! `stl/inc/ios` defines `basic_ios()` as an empty body whose members keep
//! their zero initialisers, `ios_base::_Init` as `skipws | dec`, precision six,
//! zero state and a freshly allocated default locale, and `stl/inc/xiosbase`
//! documents the `_Addstd` contract. `stl/inc/__msvc_ostream.hpp` defines the
//! non-adding constructor body as an `_Addstd` call under `if (_Addit)`, and
//! lists `unsigned short` among the explicit instantiations. The decorated
//! names are what clang's `x86_64-pc-windows-msvc` target emits for those
//! declarations; they are not copied from a vendor binary.
//!
//! Every guest call goes through the standard registry and the translated
//! guest, so the Win64 register and memory checks of the shared harness apply.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use support::{Guest, SCRATCH};
use xenora_loader::cpu::ExitReason;
use xenora_loader::imports::ImportRegistry;
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup};

const MSVCP: &str = "msvcp140.dll";
const KERNEL32: &str = "kernel32.dll";

const CHAR_UNINITIALIZED: &str =
    "??0?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAA@W4_Uninitialized@1@_N@Z";
const WIDE_UNINITIALIZED: &str =
    "??0?$basic_ostream@_WU?$char_traits@_W@std@@@std@@QEAA@W4_Uninitialized@1@_N@Z";
const USHORT_UNINITIALIZED: &str =
    "??0?$basic_ostream@GU?$char_traits@G@std@@@std@@QEAA@W4_Uninitialized@1@_N@Z";
const USHORT_CTOR: &str = "??0?$basic_ostream@GU?$char_traits@G@std@@@std@@QEAA@PEAV?$basic_streambuf@GU?$char_traits@G@std@@@1@_N@Z";
const CHAR_VBASE_DTOR: &str = "??_D?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAXXZ";
const USHORT_VBASE_DTOR: &str = "??_D?$basic_ostream@GU?$char_traits@G@std@@@std@@QEAAXXZ";
const CLASSIC: &str = "?classic@locale@std@@SAAEBV12@XZ";
const LIMIT: ExitReason = ExitReason::IllegalInstruction(0xFE);
const FIXTURE: &str = "msvc-ostream-uninitialized";
const POISON: u64 = 0xA5A5_0000_0000;

const IMPORTS: &[(&str, &str)] = &[
    (MSVCP, CHAR_UNINITIALIZED),
    (MSVCP, WIDE_UNINITIALIZED),
    (MSVCP, USHORT_UNINITIALIZED),
    (MSVCP, USHORT_CTOR),
    (MSVCP, CHAR_VBASE_DTOR),
    (MSVCP, USHORT_VBASE_DTOR),
    (MSVCP, CLASSIC),
    (KERNEL32, "GetProcessHeap"),
    (KERNEL32, "HeapSize"),
];

/// Offset of the virtual `basic_ios` base in a complete `basic_ostream`.
const IOS: u64 = 16;

fn poison(guest: &mut Guest, object: u64, words: u64) {
    for index in 0..words {
        guest
            .memory
            .write_u64(object + index * 8, POISON + index)
            .unwrap();
    }
}

fn assert_vbtable(guest: &Guest, object: u64) {
    let vbtable = guest.u64_at(object);
    assert_ne!(vbtable, 0, "vbtable pointer");
    assert_eq!(guest.u32_at(vbtable), 0, "this displacement");
    assert_eq!(guest.u32_at(vbtable + 4), IOS as u32, "base displacement");
    assert_eq!(guest.u32_at(object + 8), (POISON + 1) as u32, "alignment");
    assert_eq!(guest.u32_at(object + 12), 0, "vtordisp");
}

/// The fields the empty `basic_ios()` and `ios_base()` default constructors
/// leave behind: every member keeps its zero initialiser. `_Init`, which stores
/// `skipws | dec`, precision six and an allocated classic locale, is reached
/// only through `basic_ios::init`, not through these constructors.
fn assert_uninitialized_base(guest: &Guest, ios: u64) {
    assert_eq!(guest.u64_at(ios + 8), 0, "standard slot");
    assert_eq!(guest.u32_at(ios + 16), 0, "state is goodbit");
    assert_eq!(guest.u32_at(ios + 20), 0, "exceptions");
    assert_eq!(guest.u32_at(ios + 24), 0, "flags");
    assert_eq!(guest.u32_at(ios + 28), 0, "reserved flags");
    assert_eq!(guest.u64_at(ios + 32), 0, "precision");
    assert_eq!(guest.u64_at(ios + 40), 0, "width");
    assert_eq!(guest.u64_at(ios + 48), 0, "array");
    assert_eq!(guest.u64_at(ios + 56), 0, "callbacks");
    assert_eq!(guest.u64_at(ios + 64), 0, "locale");
    assert_eq!(guest.u64_at(ios + 72), 0, "stream buffer");
    assert_eq!(guest.u64_at(ios + 80), 0, "tie");
}

#[test]
fn standalone_uninitialized_construction_leaves_the_base_zero() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let object = SCRATCH;
    poison(&mut guest, object, 15);

    assert_eq!(
        guest.call(CHAR_UNINITIALIZED, &[object, 0, 0, 1]),
        object,
        "the constructor answers `this`"
    );
    assert_vbtable(&guest, object);
    assert_ne!(guest.u64_at(object + 16), 0, "virtual table");
    let ios = object + IOS;
    assert_uninitialized_base(&guest, ios);
    assert_eq!(guest.u64_at(ios + 88), 0, "zero-initialised fill");
    assert_eq!(guest.u64_at(object + 112), POISON + 14, "past the object");

    assert_eq!(guest.call(CHAR_VBASE_DTOR, &[object]), 0);
}

#[test]
fn adding_constructor_is_refused_before_any_mutation() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let object = SCRATCH;
    poison(&mut guest, object, 15);
    assert_eq!(
        guest.fails(CHAR_UNINITIALIZED, &[object, 0, 1, 1]),
        LIMIT,
        "`_Addstd` stays an explicit boundary"
    );
    assert_eq!(guest.u64_at(object), POISON, "vbtable untouched");
    assert_eq!(guest.u64_at(object + 96), POISON + 12, "fill untouched");
}

#[test]
fn inherited_construction_preserves_the_constructed_base() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let object = SCRATCH;
    poison(&mut guest, object, 15);

    // A most-derived construction builds the base and installs the vbtable.
    assert_eq!(guest.call(CHAR_UNINITIALIZED, &[object, 0, 0, 1]), object);
    let ios = object + IOS;
    let vftable = guest.u64_at(ios);

    // A derived constructor may have changed state and fill before it calls the
    // inherited base constructor; the non-adding body must leave them alone.
    guest.memory.write_u32(ios + 16, 2).unwrap();
    guest.memory.write_u64(ios + 88, 0x5A).unwrap();

    assert_eq!(
        guest.call(CHAR_UNINITIALIZED, &[object, 0, 0, 0]),
        object,
        "inherited path"
    );
    assert_eq!(guest.u32_at(ios + 16), 2, "state preserved");
    assert_eq!(guest.u64_at(ios + 88), 0x5A, "fill preserved");
    assert_eq!(guest.u64_at(ios + 64), 0, "locale stays zero");
    assert_eq!(guest.u64_at(ios), vftable, "this class's vtable restored");
    assert_eq!(guest.u32_at(object + 12), 0, "construction vtordisp");

    assert_eq!(guest.call(CHAR_VBASE_DTOR, &[object]), 0);
}

#[test]
fn unsigned_short_uses_the_two_byte_fill_member() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let object = SCRATCH;
    poison(&mut guest, object, 15);

    assert_eq!(guest.call(USHORT_UNINITIALIZED, &[object, 0, 0, 1]), object);
    assert_vbtable(&guest, object);
    let ios = object + IOS;
    assert_uninitialized_base(&guest, ios);
    // Only the 16-bit fill member is written; its six padding bytes keep the
    // caller's values.
    assert_eq!(guest.u16_at(ios + 88), 0, "zero-initialised fill");
    assert_eq!(
        guest.u64_at(ios + 88),
        POISON,
        "wide fill padding stays guest owned"
    );
    assert_eq!(guest.call(USHORT_VBASE_DTOR, &[object]), 0);

    // The buffer constructor fills a space and installs the borrowed buffer.
    let buffer = SCRATCH + 0x400;
    poison(&mut guest, object, 15);
    assert_eq!(guest.call(USHORT_CTOR, &[object, buffer, 0, 1]), object);
    assert_vbtable(&guest, object);
    let ios = object + IOS;
    assert_eq!(guest.u32_at(ios + 16), 0, "state");
    assert_eq!(guest.u32_at(ios + 24), 0x0201, "flags");
    assert_eq!(guest.u64_at(ios + 32), 6, "precision");
    // `_Init` allocates a default locale whose implementation is the shared
    // classic locale's.
    let locale = guest.u64_at(ios + 64);
    assert_ne!(locale, 0, "locale");
    let classic = guest.call(CLASSIC, &[]);
    assert_eq!(
        guest.u64_at(locale),
        guest.u64_at(classic),
        "shared classic locale"
    );
    assert_eq!(guest.u64_at(ios + 72), buffer, "borrowed buffer");
    assert_eq!(guest.u16_at(ios + 88), 0x20, "widened space");
    assert_eq!(guest.call(USHORT_VBASE_DTOR, &[object]), 0);
}

/// Build the original compiled guests with the native ARM64 toolchain and run
/// them through normal loader startup. The guest itself asserts every field;
/// a zero status is its own verdict, and the `_Addit` control must stop at the
/// runtime's standard-stream boundary.
fn build_fixture() -> PathBuf {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/pe")
        .join(FIXTURE)
        .join("build.sh");
    let directory =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{FIXTURE}-{}", std::process::id()));
    let build = Command::new("sh")
        .arg(&script)
        .arg(&directory)
        .output()
        .expect("run the native ostream fixture builder");
    assert!(
        build.status.success(),
        "{} failed:\n{}{}",
        script.display(),
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    directory
}

fn run_image(directory: &Path, name: &str) -> ExitReason {
    let bytes = fs::read(directory.join(name)).expect("read the compiled guest image");
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, state);
    let result = run_synthetic_startup(
        &bytes,
        StartupLayout {
            image_base: 0x1_4000_0000,
            stack_top: 0x2_0001_0000,
            tls_base: 0x3_0000_0000,
        },
        registry,
        2_000_000,
    )
    .expect("the original guest starts");
    result.execution.exit_reason
}

#[test]
fn compiled_guests_construct_all_three_specializations() {
    let directory = build_fixture();
    assert_eq!(
        run_image(&directory, "ostream-uninitialized.exe"),
        ExitReason::ProcessExit(0),
        "the compiled guest reports its own field checks"
    );
    assert_eq!(
        run_image(&directory, "ostream-uninitialized-ADDIT.exe"),
        LIMIT,
        "`_Addit` stays an explicit boundary"
    );
    fs::remove_dir_all(&directory).expect("remove generated fixture images");
}

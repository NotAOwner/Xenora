// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use xenora_package_vfs::{MAX_OVERLAY_FILE_BYTES, PackageMount, UserOverlayVfs, VfsError};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "xenora-overlay-test-{}-{nanos}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn mount(drive: char, root: PathBuf) -> PackageMount {
    PackageMount { drive, root }
}

fn write_host(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn overlay(temp: &TempRoot, package: PathBuf) -> (UserOverlayVfs, PathBuf) {
    let overlay_root = temp.dir("overlay");
    let vfs = UserOverlayVfs::new(vec![mount('D', package)], &overlay_root).unwrap();
    (vfs, overlay_root)
}

#[test]
fn overlay_write_shadows_package_and_never_touches_it() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("Assets/config.bin"), b"package");
    let (vfs, overlay_root) = overlay(&temp, package.clone());

    assert_eq!(vfs.read_file(r"D:\Assets\config.bin").unwrap(), b"package");
    vfs.write_file(r"D:\Assets\config.bin", b"user").unwrap();
    assert_eq!(vfs.read_file(r"D:\Assets\config.bin").unwrap(), b"user");
    assert_eq!(vfs.read_file(r"d:\assets\CONFIG.BIN").unwrap(), b"user");
    // The immutable package layer still serves its original bytes, and the
    // overlay copy lives only under the overlay root.
    assert_eq!(
        vfs.package_vfs()
            .read_file(r"D:\Assets\config.bin")
            .unwrap(),
        b"package"
    );
    assert_eq!(
        std::fs::read(package.join("Assets/config.bin")).unwrap(),
        b"package"
    );
    let written: PathBuf = std::fs::read_dir(overlay_root.join("D/Assets"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_file())
        .unwrap();
    assert_eq!(std::fs::read(written).unwrap(), b"user");
}

#[test]
fn replacement_keeps_one_overlay_entry_across_letter_case() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("save.bin"), b"v1");
    let (vfs, _) = overlay(&temp, package.clone());

    vfs.write_file(r"D:\Save.BIN", b"first").unwrap();
    vfs.write_file(r"D:\SAVE.bin", b"second").unwrap();
    vfs.write_file(r"d:\save.bin", b"third").unwrap();
    assert_eq!(vfs.read_file(r"D:\save.bin").unwrap(), b"third");

    let names: Vec<String> = std::fs::read_dir(temp.0.join("overlay/D"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_str().unwrap().to_owned())
        .filter(|name| !name.starts_with(".xnwhiteout-") && !name.contains(".xnwrite-"))
        .collect();
    assert_eq!(names.len(), 1, "one overlay entry: {names:?}");
}

#[test]
fn whiteout_deletes_shadow_both_layers_until_rewritten() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("data/state.bin"), b"package");
    let (vfs, _) = overlay(&temp, package.clone());

    vfs.write_file(r"D:\data\state.bin", b"user").unwrap();
    vfs.delete_file(r"D:\DATA\STATE.BIN").unwrap();
    assert_eq!(
        vfs.read_file(r"D:\data\state.bin").unwrap_err(),
        VfsError::NotFound
    );
    assert!(!vfs.file_exists(r"D:\data\state.bin").unwrap());
    // The package copy is still physically present but shadowed.
    assert!(package.join("data/state.bin").is_file());

    // Deleting a shadowed package file is idempotent.
    vfs.delete_file(r"D:\data\state.bin").unwrap();

    // A new write lifts the whiteout in both layers.
    vfs.write_file(r"D:\data\state.bin", b"again").unwrap();
    assert_eq!(vfs.read_file(r"D:\data\state.bin").unwrap(), b"again");
    assert!(vfs.file_exists(r"D:\data\state.bin").unwrap());
}

#[test]
fn deleting_an_absent_file_fails_and_changes_nothing() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    let (vfs, _) = overlay(&temp, package.clone());

    assert_eq!(
        vfs.delete_file(r"D:\missing.bin").unwrap_err(),
        VfsError::NotFound
    );
    vfs.write_file(r"D:\user-only.bin", b"only").unwrap();
    vfs.delete_file(r"D:\user-only.bin").unwrap();
    assert_eq!(
        vfs.read_file(r"D:\user-only.bin").unwrap_err(),
        VfsError::NotFound
    );
    // No package file exists, so a second delete reports NotFound again.
    assert_eq!(
        vfs.delete_file(r"D:\user-only.bin").unwrap_err(),
        VfsError::NotFound
    );
    assert!(!vfs.file_exists(r"D:\user-only.bin").unwrap());
}

#[test]
fn overlay_reads_fall_back_to_the_package_layer() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("tables/numbers.bin"), &[1, 2, 3]);
    write_host(&package.join("other.bin"), b"untouched");
    let (vfs, _) = overlay(&temp, package.clone());

    assert_eq!(
        vfs.read_file(r"T:\tables\numbers.bin").unwrap_err(),
        VfsError::DriveNotMounted
    );
    assert_eq!(vfs.read_file(r"D:\tables\numbers.bin").unwrap(), [1, 2, 3]);
    vfs.write_file(r"D:\tables\extra.bin", b"new").unwrap();
    assert_eq!(vfs.read_file(r"D:\tables\extra.bin").unwrap(), b"new");
    assert_eq!(vfs.read_file(r"D:\other.bin").unwrap(), b"untouched");
}

#[test]
fn traversal_control_characters_and_reserved_names_are_rejected() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("ok.txt"), b"ok");
    let (vfs, _) = overlay(&temp, package.clone());

    for path in [
        r"D:\..\outside",
        r"D:\a\..\ok.txt",
        r"D:\.\ok.txt",
        "D:",
        "/tmp/passwd",
    ] {
        assert_eq!(
            vfs.write_file(path, b"x").unwrap_err(),
            VfsError::InvalidPath,
            "write {path}"
        );
        assert_eq!(
            vfs.delete_file(path).unwrap_err(),
            VfsError::InvalidPath,
            "delete {path}"
        );
    }
    // A bare drive root names a directory, not a file.
    assert_eq!(vfs.write_file(r"D:\", b"x").unwrap_err(), VfsError::NotFile);
    assert_eq!(vfs.delete_file(r"D:\").unwrap_err(), VfsError::NotFile);
    // Reserved overlay-namespace components cannot be written.
    for path in [
        r"D:\.xnwhiteout-ok.txt",
        r"D:\.xnwhiteout-",
        r"D:\dir\.xnwrite-1-0.tmp",
    ] {
        assert_eq!(
            vfs.write_file(path, b"x").unwrap_err(),
            VfsError::InvalidPath,
            "{path}"
        );
    }
}

#[test]
fn symlinks_in_the_overlay_are_refused() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    let outside = temp.dir("outside");
    write_host(&outside.join("secret.txt"), b"secret");
    write_host(&package.join("real.bin"), b"real");
    let overlay_root = temp.dir("overlay");
    std::fs::create_dir_all(overlay_root.join("D")).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.txt"), overlay_root.join("D/link.bin"))
        .unwrap();
    std::os::unix::fs::symlink(&outside, overlay_root.join("D/linkdir")).unwrap();

    // Symlinked overlay content is refused when the overlay is built.
    assert_eq!(
        UserOverlayVfs::new(vec![mount('D', package.clone())], &overlay_root)
            .map(|_| ())
            .unwrap_err(),
        VfsError::InvalidPath
    );

    // A symlink injected after construction is refused on use, and a
    // symlinked overlay root is refused at construction.
    std::fs::remove_file(overlay_root.join("D/link.bin")).unwrap();
    std::fs::remove_file(overlay_root.join("D/linkdir")).unwrap();
    let vfs = UserOverlayVfs::new(vec![mount('D', package)], &overlay_root).unwrap();
    std::os::unix::fs::symlink(&outside, overlay_root.join("D/linkdir")).unwrap();
    assert_eq!(
        vfs.write_file(r"D:\linkdir\escape.bin", b"x").unwrap_err(),
        VfsError::InvalidPath
    );
    assert!(overlay_root.join("D/linkdir").symlink_metadata().is_ok());

    let aliased = temp.0.join("overlay-alias");
    std::os::unix::fs::symlink(&overlay_root, &aliased).unwrap();
    let package2 = temp.dir("package2");
    assert_eq!(
        UserOverlayVfs::new(vec![mount('D', package2)], &aliased)
            .map(|_| ())
            .unwrap_err(),
        VfsError::InvalidPath
    );
}

#[test]
fn external_markers_and_stale_temporary_files_are_handled() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("config.bin"), b"package");
    let overlay_root = temp.dir("overlay");
    std::fs::create_dir_all(overlay_root.join("D")).unwrap();
    write_host(&overlay_root.join("D/.xnwhiteout-CONFIG.BIN"), b"");
    write_host(&overlay_root.join("D/.xnwrite-999-0.tmp"), b"stale");

    let vfs = UserOverlayVfs::new(vec![mount('D', package)], &overlay_root).unwrap();
    // The externally placed marker, whatever its case, shadows the package.
    assert_eq!(
        vfs.read_file(r"D:\config.bin").unwrap_err(),
        VfsError::NotFound
    );
    // Stale temporary files are removed at construction.
    assert!(!overlay_root.join("D/.xnwrite-999-0.tmp").exists());
    // Writing lifts the marker and publishes the new copy.
    vfs.write_file(r"D:\config.bin", b"fresh").unwrap();
    assert_eq!(vfs.read_file(r"D:\config.bin").unwrap(), b"fresh");
}

#[test]
fn overlay_directories_are_not_files() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("a/b.bin"), b"deep");
    let (vfs, _) = overlay(&temp, package.clone());

    vfs.write_file(r"D:\dir\inner.bin", b"x").unwrap();
    assert_eq!(vfs.read_file(r"D:\dir").unwrap_err(), VfsError::NotFile);
    assert_eq!(
        vfs.write_file(r"D:\dir", b"x").unwrap_err(),
        VfsError::NotFile
    );
    // The overlay directory shadows its exact path but not other package
    // paths: union resolution is per complete path.
    assert_eq!(vfs.read_file(r"D:\a\b.bin").unwrap(), b"deep");
}

#[test]
fn oversized_overlay_writes_are_refused() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    let (vfs, _) = overlay(&temp, package.clone());

    let oversized = vec![0u8; MAX_OVERLAY_FILE_BYTES as usize + 1];
    assert_eq!(
        vfs.write_file(r"D:\big.bin", &oversized).unwrap_err(),
        VfsError::FileTooLarge
    );
    assert!(!vfs.file_exists(r"D:\big.bin").unwrap());
}

#[test]
fn close_expires_overlay_operations() {
    let temp = TempRoot::new();
    let package = temp.dir("package");
    write_host(&package.join("ok.txt"), b"ok");
    let (vfs, _) = overlay(&temp, package.clone());
    vfs.close();
    assert_eq!(
        vfs.read_file(r"D:\ok.txt").unwrap_err(),
        VfsError::HandleExpired
    );
    assert_eq!(
        vfs.write_file(r"D:\ok.txt", b"x").unwrap_err(),
        VfsError::HandleExpired
    );
    assert_eq!(
        vfs.delete_file(r"D:\ok.txt").unwrap_err(),
        VfsError::HandleExpired
    );
    assert_eq!(
        vfs.file_exists(r"D:\ok.txt").unwrap_err(),
        VfsError::HandleExpired
    );
    assert_eq!(
        vfs.package_vfs().read_file(r"D:\ok.txt").unwrap_err(),
        VfsError::HandleExpired
    );
}

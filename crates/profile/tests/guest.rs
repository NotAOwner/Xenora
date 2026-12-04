// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use xenora_profile::{
    DEFAULT_GUEST_DISPLAY_NAME, GuestProfileStore, MAX_PROFILE_KEYS, MAX_PROFILE_VALUE_BYTES,
    ProfileError, ProfileValue,
};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const PROFILE_FILE: &str = "guest-profile.xnpr";

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "xenora-guest-profile-test-{}-{nanos}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn profile_path(&self) -> PathBuf {
        self.0.join(PROFILE_FILE)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn fresh_profile_defaults_and_typed_round_trip() {
    let root = TempRoot::new();
    let store = GuestProfileStore::open(&root.0).unwrap();
    assert_eq!(store.display_name().unwrap(), DEFAULT_GUEST_DISPLAY_NAME);
    assert!(store.setting_keys().unwrap().is_empty());

    store.set_display_name("Soleil").unwrap();
    store.set_setting("volume", ProfileValue::U32(7)).unwrap();
    store
        .set_setting("invert-y", ProfileValue::Bool(true))
        .unwrap();
    store
        .set_setting("play-time", ProfileValue::U64(1_000_000))
        .unwrap();
    store.set_setting("offset", ProfileValue::I64(-42)).unwrap();
    store
        .set_setting("language", ProfileValue::Utf8("fr-FR".to_owned()))
        .unwrap();
    store
        .set_setting("layout", ProfileValue::Bytes(vec![1, 2, 3, 250]))
        .unwrap();
    // Replacing a value keeps one key.
    store.set_setting("volume", ProfileValue::U32(11)).unwrap();
    store.save().unwrap();

    drop(store);
    let reopened = GuestProfileStore::open(&root.0).unwrap();
    assert_eq!(reopened.display_name().unwrap(), "Soleil");
    assert_eq!(
        reopened.setting_keys().unwrap(),
        vec![
            "invert-y".to_owned(),
            "language".to_owned(),
            "layout".to_owned(),
            "offset".to_owned(),
            "play-time".to_owned(),
            "volume".to_owned()
        ]
    );
    assert_eq!(
        reopened.setting("volume").unwrap(),
        Some(ProfileValue::U32(11))
    );
    assert_eq!(
        reopened.setting("invert-y").unwrap(),
        Some(ProfileValue::Bool(true))
    );
    assert_eq!(
        reopened.setting("play-time").unwrap(),
        Some(ProfileValue::U64(1_000_000))
    );
    assert_eq!(
        reopened.setting("offset").unwrap(),
        Some(ProfileValue::I64(-42))
    );
    assert_eq!(
        reopened.setting("language").unwrap(),
        Some(ProfileValue::Utf8("fr-FR".to_owned()))
    );
    assert_eq!(
        reopened.setting("layout").unwrap(),
        Some(ProfileValue::Bytes(vec![1, 2, 3, 250]))
    );
    assert_eq!(reopened.setting("missing").unwrap(), None);

    // Deleting a key persists after the next save.
    reopened.delete_setting("invert-y").unwrap();
    reopened.delete_setting("absent").unwrap();
    reopened.save().unwrap();
    drop(reopened);
    let reopened = GuestProfileStore::open(&root.0).unwrap();
    assert_eq!(reopened.setting("invert-y").unwrap(), None);
    assert_eq!(reopened.setting_keys().unwrap().len(), 5);
}

#[test]
fn validation_bounds_are_enforced_before_persistence() {
    let root = TempRoot::new();
    let store = GuestProfileStore::open(&root.0).unwrap();

    store.set_display_name("").unwrap_err();
    store.set_display_name(&"x".repeat(65)).unwrap_err();
    store.set_display_name("bad\u{1}name").unwrap_err();

    for key in ["", "..", "a/b", "a b", " clé!", &"k".repeat(65)] {
        assert_eq!(
            store
                .set_setting(key, ProfileValue::Bool(true))
                .unwrap_err(),
            ProfileError::InvalidStore(
                "setting key must be 1..=64 bytes of ASCII letters, digits, `_` or `-`"
            ),
            "{key:?}"
        );
    }
    assert_eq!(
        store
            .set_setting(
                "text",
                ProfileValue::Utf8("x".repeat(MAX_PROFILE_VALUE_BYTES + 1))
            )
            .unwrap_err(),
        ProfileError::InvalidStore("setting value exceeds the 64 KiB bound")
    );
    assert_eq!(
        store
            .set_setting(
                "bytes",
                ProfileValue::Bytes(vec![0; MAX_PROFILE_VALUE_BYTES + 1])
            )
            .unwrap_err(),
        ProfileError::InvalidStore("setting value exceeds the 64 KiB bound")
    );

    for index in 0..MAX_PROFILE_KEYS {
        store
            .set_setting(&format!("key-{index}"), ProfileValue::U32(index as u32))
            .unwrap();
    }
    assert_eq!(
        store
            .set_setting("one-more", ProfileValue::Bool(false))
            .unwrap_err(),
        ProfileError::InvalidStore("too many settings")
    );
    // Replacing an existing key is still allowed at the bound.
    store.set_setting("key-0", ProfileValue::U32(9)).unwrap();

    // Nothing invalid was persisted: the store still has no file until save.
    assert!(!root.profile_path().exists());
}

#[test]
fn corrupt_profiles_fail_closed_and_old_snapshots_survive() {
    let root = TempRoot::new();
    let store = GuestProfileStore::open(&root.0).unwrap();
    store.set_display_name("Valid").unwrap();
    store.set_setting("keep", ProfileValue::U32(1)).unwrap();
    store.save().unwrap();
    let good = std::fs::read(root.profile_path()).unwrap();

    // Truncated, empty and foreign-magic files fail closed.
    std::fs::write(root.profile_path(), &good[..good.len() - 1]).unwrap();
    assert!(GuestProfileStore::open(&root.0).is_err());
    std::fs::write(root.profile_path(), []).unwrap();
    assert!(GuestProfileStore::open(&root.0).is_err());
    let mut foreign = good.clone();
    foreign[0] = b'Z';
    std::fs::write(root.profile_path(), &foreign).unwrap();
    assert!(GuestProfileStore::open(&root.0).is_err());

    // A flipped payload byte breaks the checksum.
    let mut flipped = good.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 0xff;
    std::fs::write(root.profile_path(), &flipped).unwrap();
    assert_eq!(
        GuestProfileStore::open(&root.0).map(|_| ()).unwrap_err(),
        ProfileError::InvalidStore("guest profile data is corrupt")
    );

    // The last valid snapshot still round-trips after being restored.
    std::fs::write(root.profile_path(), &good).unwrap();
    let store = GuestProfileStore::open(&root.0).unwrap();
    assert_eq!(store.display_name().unwrap(), "Valid");
    assert_eq!(store.setting("keep").unwrap(), Some(ProfileValue::U32(1)));
}

#[test]
fn save_replaces_atomically_and_cleans_temporary_files() {
    let root = TempRoot::new();
    let store = GuestProfileStore::open(&root.0).unwrap();
    store
        .set_setting("generation", ProfileValue::U32(1))
        .unwrap();
    store.save().unwrap();
    store
        .set_setting("generation", ProfileValue::U32(2))
        .unwrap();
    store
        .set_setting("extra", ProfileValue::Bool(true))
        .unwrap();
    store.save().unwrap();

    // No temporary file is left behind by successful saves.
    for entry in std::fs::read_dir(&root.0).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(!name.to_str().unwrap().starts_with(".guest-profile-"));
    }
    drop(store);
    let reopened = GuestProfileStore::open(&root.0).unwrap();
    assert_eq!(
        reopened.setting("generation").unwrap(),
        Some(ProfileValue::U32(2))
    );
    assert_eq!(
        reopened.setting("extra").unwrap(),
        Some(ProfileValue::Bool(true))
    );

    // A stale temporary file from an interrupted save is removed on open.
    std::fs::write(root.0.join(".guest-profile-999-0.tmp"), b"interrupted").unwrap();
    drop(reopened);
    let reopened = GuestProfileStore::open(&root.0).unwrap();
    assert_eq!(
        reopened.setting("generation").unwrap(),
        Some(ProfileValue::U32(2))
    );
    assert!(!root.0.join(".guest-profile-999-0.tmp").exists());

    // Closing the store expires its operations before any save.
    reopened.close();
    assert_eq!(
        reopened.display_name().unwrap_err(),
        ProfileError::HandleExpired
    );
    assert_eq!(reopened.save().unwrap_err(), ProfileError::HandleExpired);
}

#[test]
fn symlinked_profile_storage_is_refused() {
    let root = TempRoot::new();
    let store = GuestProfileStore::open(&root.0).unwrap();
    store.save().unwrap();
    drop(store);

    let outside = root.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(root.profile_path(), outside.join("profile.xnpr")).unwrap();
    assert_eq!(
        GuestProfileStore::open(&outside).map(|_| ()).unwrap_err(),
        ProfileError::InvalidStore("symlinked profile storage")
    );

    // A symlink planted next to the stored profile is refused on open.
    std::os::unix::fs::symlink(&outside, root.0.join("linked")).unwrap();
    assert_eq!(
        GuestProfileStore::open(&root.0).map(|_| ()).unwrap_err(),
        ProfileError::InvalidStore("symlinked profile storage")
    );
}

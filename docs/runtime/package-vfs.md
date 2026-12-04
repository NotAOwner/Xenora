# Read-only package VFS and user overlay

`xenora-package-vfs` is an original host-side package virtualization layer. It
maps Windows-style drive paths such as `D:\assets\config.bin` and
`T:\tables\data.bin` onto explicitly mounted host package directories, and can
add one isolated writable user overlay above those immutable mounts. It is
not a guest Win32 file ABI, package compression/encryption format, or authentic
Xbox package layout.

The crate has `#![forbid(unsafe_code)]` and no external dependencies.

## Mount table and paths

A `PackageVfs` is immutable after construction. It contains 1 to 16 mounts.
Each mount has one ASCII drive letter, case-insensitive at lookup, and a
canonical existing host directory. Duplicate drive letters are rejected. The
host directories are caller-selected package sandboxes; external mutation while
the VFS is active is outside the supported model.

Virtual paths must begin with `<drive>:\` or `<drive>:/`. Both slash forms are
then accepted as separators, repeated separators collapse, and components are
matched case-insensitively using Unicode lowercase comparison. That comparison
is a deterministic host approximation, not a claim of exact Windows NTFS
case-mapping behavior. Paths are limited to 1024 bytes and 64 components.

The resolver rejects drive-relative paths, host absolute paths, control
characters, `.` and `..` components, symlinks at the mount root or beneath it,
ambiguous case-folded duplicate entries, non-directory intermediate components
and any resolution outside the mount root. Opening a directory is `NotFile`.

## Files, handles and budgets

Only regular files can be opened. One file is at most 64 MiB. Every open file
gets an independent closeable handle; one VFS supports at most 256 live file
handles. Closing the VFS expires all derived handles. Reads through a handle
are serialized and always start at byte zero.

Concurrent whole-file reads reserve their captured file size against a
128 MiB per-VFS pending-read memory budget. Reservation failure returns
`ReadBudgetExceeded` before allocating the output buffer. Package content is
treated as immutable; external truncation or replacement during a read is not a
supported consistency case.

## Unsupported contracts

- the immutable `PackageVfs` table itself has no write, delete or rename
  operations; writes exist only in the dedicated user overlay described above;
- no guest Win32 file-service or loader registration;
- no authentic Xbox package, compression, encryption or signature format;
- no network, cloud or drive-policy behavior;
- no cross-process protection against external mutation of mounted directories.

## User overlay

A `UserOverlayVfs` is built from the same validated mount table plus one
dedicated overlay host directory. The overlay is a complete shadow tree: a
virtual path resolves in the overlay first, and only a path with no overlay
entry falls back to the package mounts. Resolution is per complete path, so an
overlay directory never hides package files that live beside it.

Writes and deletes never touch a package mount:

- `write_file` places one regular file of at most 64 MiB in the overlay through
  a synchronized temporary file and an atomic rename. Writing an existing
  virtual path replaces the earlier overlay copy, including one recorded under
  different letter case, so one virtual path always has at most one overlay
  entry. A write also lifts any recorded whiteout.
- `delete_file` removes the overlay copy, when present, and records a whiteout
  marker (`.xnwhiteout-<lowercased-name>`) that shadows the package file. The
  delete is idempotent for a shadowed package file and reports `NotFound` when
  no layer holds the file.

Overlay bounds: at most 4096 content files and 256 MiB of content bytes per
overlay tree, both validated again when an overlay is reopened. Component names
colliding with the overlay's own marker and temporary namespace
(`.xnwhiteout-*`, `.xnwrite-*.tmp`) are rejected as virtual path components.
The overlay root and every entry in it are checked against symlinks at
construction and on every use, and overlay directories are created one level
at a time after each existing level is verified, so a write cannot be redirected
through an externally planted symlink. Writes for one overlay are serialized by
an internal lock; readers may always observe either the complete old or the
complete new state of one file.

## Unsupported contracts

- the immutable `PackageVfs` table itself has no write, delete or rename
  operations; writes exist only in the dedicated user overlay described above;
- no guest Win32 file-service or loader registration;
- no authentic Xbox package, compression, encryption or signature format;
- no network, cloud or drive-policy behavior;
- no cross-process protection against external mutation of mounted directories.

## Verification

```sh
cargo test --locked -p xenora-package-vfs
cargo clippy --locked -j 4 -p xenora-package-vfs --all-targets -- -D warnings
```

Tests cover multi-mount reads, lowercase drives, slash normalization,
case-insensitive component lookup, traversal and host-absolute path refusal,
missing paths, directories, duplicate mounts, oversized sparse files, symlinked
roots/components, handle limits and expiry, VFS close, concurrent opens and
reads, 10,000 open/close churn cycles, path-length and component-count bounds,
repeated-separator normalization, and a deterministic 2,048-case adversarial
path corpus that combines malformed prefixes, traversal tokens, controls and
separator ambiguity without escaping the package root.

The overlay suite covers overlay writes shadowing package files without
modifying them, union reads falling back to the package layer, case-insensitive
replacement keeping one overlay entry, whiteout deletes shadowing both layers
and being lifted by a rewrite, absent-file deletes, traversal and reserved
namespace-name refusal, symlink refusal at construction and after external
injection, externally placed markers and stale temporary cleanup, directory
targets, oversized writes and close expiry. Evidence is local Apple Silicon
host evidence only.

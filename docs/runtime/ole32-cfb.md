# OLE32 structured storage and compound files

Xenora provides a bounded process-local implementation of the public Microsoft Compound File Binary File Format (CFB) and structured storage interfaces for original PE32+ witnesses. The file format is implemented in dependency-free safe Rust in `crates/cfb`.

## Compound file representation

The reader and writer support version 3 with 512-byte sectors and version 4 with 4096-byte sectors. Stream sizes are read according to the respective directory layout. The decoder checks the header, sector tables, ownership of allocation chains, directory containment and sibling ordering before exposing entries. The directory allocation uses a canonical red-black tree constructed in CFB order (UTF-16 unit count followed by simple uppercase UTF-16 unit values). Entries are held in a bounded hierarchy and the writer reconstructs allocation tables when serializing a changed document. This also reclaims freed sectors and moves stream data between the 64-byte mini sectors and regular sectors at the 4096-byte cutoff.

The standalone crate limits total logical stream data to 64 MiB, the directory to 4096 entries, and encoded images to 96 MiB. Multiple DIFAT sectors are exercised in v3. The cap is below the v4 DIFAT extension threshold. The reader requires minor revision 0x003e. The writer initializes transaction signatures to zero. Modern simple uppercase conversion follows the Unicode data bundled with Rust. Comparisons specific to historical Windows Unicode tables have not been tested. The reader accepts the sibling-tree conditions in MS-CFB section 2.6.4 and the writer also produces equal black heights. CFB storage entries carry CLSIDs, state bits and creation/modification times. Stream CLSIDs and timestamps required to be zero are checked. Stream state bits are preserved for input compatibility. Root creation and access times for file-backed storage are kept by the synthetic file system.

## Guest API

`ole32.dll` registers `StgCreateStorageEx`, `StgOpenStorageEx`, `StgCreateDocfile`, `StgOpenStorage`, `StgIsStorageFile`, `StgCreateDocfileOnILockBytes`, `StgOpenStorageOnILockBytes`, `StgIsStorageILockBytes`, `CreateILockBytesOnHGlobal`, `GetHGlobalFromILockBytes`, `WriteClassStg`, `ReadClassStg`, `WriteFmtUserTypeStg`, `ReadFmtUserTypeStg` and `StgSetTimes`.

The COM interfaces use independent guest vtables with public Win64 slot order. `IStorage` supports named stream and storage creation/opening, same-document moves, atomic moves between two direct file-backed documents and moves between two private transacted working images, hierarchy copies with empty exclusion lists, directory iteration over metadata snapshots, deletion, rename, storage metadata and root transaction operations. `IStream` supports seek, random writes, resizing, bounded copies to other Xenora storage streams and independent-position clones. `ILockBytes` exposes random access to a real guest process heap block with a logical size, and `GetHGlobalFromILockBytes` reports the current allocation. `IEnumSTATSTG` enumerates children in canonical order, with independent clone/reset/skip state. The 80-byte Win64 `STATSTG` stores its name pointer at offset 0, object type at 8, size at 16, times at 24/32/40, access mode at 48, CLSID at 56 and state flags at 72. Returned names use the same task allocator as `CoTaskMemFree`.

Only the synthetic `C:` drive is used. The runtime allows eight open documents, 1024 live COM objects and a maximum 16 MiB serialized image. Root storage supports `STGM_READ`, `STGM_WRITE`, `STGM_READWRITE`, `STGM_CREATE`, documented share flags and `STGM_TRANSACTED` in the bounded process-local share model. Child objects use exclusive sharing, with independent stream clones. The root-only sharing policy rejects simultaneous opens within the process. A direct-mode mutation serializes a candidate document and publishes the replacement atomically against the synthetic drive quota. The root transaction keeps a private working document and a committed snapshot. `Commit(STGC_DEFAULT)` and `Commit(STGC_OVERWRITE)` publish the working image. `Revert` restores the committed snapshot and invalidates previously acquired descendants. Closing a parent invalidates its descendants. Unique object/session serials prevent stale descendants from becoming usable when the guest allocator reuses an address.

`WriteFmtUserTypeStg` and `ReadFmtUserTypeStg` support a bounded MS-OLEDS CompObj stream containing an ASCII user type and predefined numeric clipboard format. Registered clipboard format names, Unicode extensions, cross-process sharing or distributed locks, COM/RPC wire marshaling, arbitrary externally implemented `IStorage`/`IStream`/`ILockBytes` objects, nonempty CopyTo exclusions and cross-document MOVE between mixed direct/transacted sessions or direct memory-backed documents are outside this profile. Region locking, child storage transactions, unsupported option flags and other unsupported operations return HRESULT failures. Storage entries have creation and modification times. Last-access times inside CFB directory entries are unavailable. `StgSetTimes` sets synthetic file creation/access/modification times.

## Public reference and local evidence

- [MS-CFB specification](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/53989ce4-7b05-4f8d-829b-d08d6148375b), including header, allocation chain and directory rules.
- [MS-CFB section 2.6.4, red-black trees](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/d30e462c-5f8a-435b-9c4c-cc0b9ea89956).
- [MS-OLEDS CompObj stream](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-oleds/142e0420-2f74-4ed9-829b-0b3d5a684d01).
- [IStorage](https://learn.microsoft.com/en-us/windows/win32/api/objidl/nn-objidl-istorage), [IStream](https://learn.microsoft.com/en-us/windows/win32/api/objidl/nn-objidl-istream), [ILockBytes](https://learn.microsoft.com/en-us/windows/win32/api/objidl/nn-objidl-ilockbytes), [IEnumSTATSTG](https://learn.microsoft.com/en-us/windows/win32/api/objidl/nn-objidl-ienumstatstg), and [STATSTG](https://learn.microsoft.com/en-us/windows/win32/api/objidl/ns-objidl-statstg).
- [StgCreateStorageEx](https://learn.microsoft.com/en-us/windows/win32/api/coml2api/nf-coml2api-stgcreatestorageex) and [StgOpenStorageEx](https://learn.microsoft.com/en-us/windows/win32/api/coml2api/nf-coml2api-stgopenstorageex).

The original Python oracle writes and reads CFB v3 and v4 independently. Reciprocal tests compare stream contents, hierarchy, directory invariants, cutoff behavior and allocation tables including multiple v3 DIFAT sectors. The Rust tests exercise deterministic truncation, malformed chains and bounds. The freestanding synthetic guest is built with the repository's native Clang and LLD cross-target toolchain, and executed through both the x86-64 interpreter and ARM64 dynamic binary translator at scheduler quanta 1 and 64.

```sh
cargo test --locked -p xenora-cfb
cargo test --locked -p xenora-loader --test runtime_ole32_cfb --test guest_ole32_cfb
fixtures/pe/ole32-cfb-storage/build.sh --check
```

The local results establish the tested synthetic guest behavior. Windows runtime comparison, Xbox hardware verification, full COM conformance and game execution remain unverified.

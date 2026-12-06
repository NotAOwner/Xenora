// SPDX-License-Identifier: GPL-3.0-or-later
// Original freestanding Win64 guest declarations derived from Microsoft Learn
// objidl.h, coml2api.h and the public Structured Storage documentation.
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef long long i64;
typedef int hr;
typedef struct { u32 a; u16 b, c; u8 d[8]; } guid;
typedef struct {
    u16 *name; u32 type; u64 size, modified, created, accessed;
    u32 mode, locks; guid clsid; u32 state, reserved;
} statstg;
typedef struct { u16 version, reserved; u32 sector; const u16 *template_file; } stgoptions;
typedef struct storage storage;
typedef struct stream stream;
typedef struct lockbytes lockbytes;
typedef struct enumerator enumerator;
typedef struct {
    hr (*query)(storage *, const guid *, void **);
    u32 (*addref)(storage *);
    u32 (*release)(storage *);
    hr (*create_stream)(storage *, const u16 *, u32, u32, u32, stream **);
    hr (*open_stream)(storage *, const u16 *, void *, u32, u32, stream **);
    hr (*create_storage)(storage *, const u16 *, u32, u32, u32, storage **);
    hr (*open_storage)(storage *, const u16 *, storage *, u32, const u16 **, u32, storage **);
    hr (*copy)(storage *, u32, const guid *, const u16 **, storage *);
    hr (*move)(storage *, const u16 *, storage *, const u16 *, u32);
    hr (*commit)(storage *, u32);
    hr (*revert)(storage *);
    hr (*enumerate)(storage *, u32, void *, u32, enumerator **);
    hr (*destroy)(storage *, const u16 *);
    hr (*rename)(storage *, const u16 *, const u16 *);
    hr (*times)(storage *, const u16 *, const u64 *, const u64 *, const u64 *);
    hr (*setclass)(storage *, const guid *);
    hr (*state)(storage *, u32, u32);
    hr (*stat)(storage *, statstg *, u32);
} storage_vtable;
struct storage { const storage_vtable *v; };
typedef struct {
    hr (*query)(stream *, const guid *, void **);
    u32 (*addref)(stream *);
    u32 (*release)(stream *);
    hr (*read)(stream *, void *, u32, u32 *);
    hr (*write)(stream *, const void *, u32, u32 *);
    hr (*seek)(stream *, i64, u32, u64 *);
    hr (*size)(stream *, u64);
    hr (*copy)(stream *, stream *, u64, u64 *, u64 *);
    hr (*commit)(stream *, u32);
    hr (*revert)(stream *);
    hr (*lock)(stream *, u64, u64, u32);
    hr (*unlock)(stream *, u64, u64, u32);
    hr (*stat)(stream *, statstg *, u32);
    hr (*clone)(stream *, stream **);
} stream_vtable;
struct stream { const stream_vtable *v; };
typedef struct {
    hr (*query)(lockbytes *, const guid *, void **);
    u32 (*addref)(lockbytes *);
    u32 (*release)(lockbytes *);
    hr (*read)(lockbytes *, u64, void *, u32, u32 *);
    hr (*write)(lockbytes *, u64, const void *, u32, u32 *);
    hr (*flush)(lockbytes *);
    hr (*size)(lockbytes *, u64);
    hr (*lock)(lockbytes *, u64, u64, u32);
    hr (*unlock)(lockbytes *, u64, u64, u32);
    hr (*stat)(lockbytes *, statstg *, u32);
} lock_vtable;
struct lockbytes { const lock_vtable *v; };
typedef struct {
    hr (*query)(enumerator *, const guid *, void **);
    u32 (*addref)(enumerator *);
    u32 (*release)(enumerator *);
    hr (*next)(enumerator *, u32, statstg *, u32 *);
    hr (*skip)(enumerator *, u32);
    hr (*reset)(enumerator *);
    hr (*clone)(enumerator *, enumerator **);
} enum_vtable;
struct enumerator { const enum_vtable *v; };
_Static_assert(sizeof(statstg) == 80, "Win64 STATSTG layout");
_Static_assert(__builtin_offsetof(statstg, clsid) == 56, "Win64 CLSID offset");
_Static_assert(sizeof(stgoptions) == 16, "Win64 STGOPTIONS layout");

#define IMPORT __declspec(dllimport)
IMPORT void ExitProcess(u32);
IMPORT u64 CreateFileW(const u16 *, u32, u32, void *, u32, u32, u64);
IMPORT int ReadFile(u64, void *, u32, u32 *, void *);
IMPORT int WriteFile(u64, const void *, u32, u32 *, void *);
IMPORT int CloseHandle(u64);
IMPORT void CoTaskMemFree(void *);
IMPORT hr StgCreateDocfile(const u16 *, u32, u32, storage **);
IMPORT hr StgOpenStorage(const u16 *, storage *, u32, const u16 **, u32, storage **);
IMPORT hr StgCreateStorageEx(const u16 *, u32, u32, u32, const stgoptions *, void *, const guid *, void **);
IMPORT hr StgOpenStorageEx(const u16 *, u32, u32, u32, stgoptions *, void *, const guid *, void **);
IMPORT hr StgIsStorageFile(const u16 *);
IMPORT hr StgIsStorageILockBytes(lockbytes *);
IMPORT hr StgCreateDocfileOnILockBytes(lockbytes *, u32, u32, storage **);
IMPORT hr StgOpenStorageOnILockBytes(lockbytes *, storage *, u32, const u16 **, u32, storage **);
IMPORT hr CreateILockBytesOnHGlobal(u64, int, lockbytes **);
IMPORT hr GetHGlobalFromILockBytes(lockbytes *, u64 *);
IMPORT hr WriteClassStg(storage *, const guid *);
IMPORT hr ReadClassStg(storage *, guid *);

static const guid iid_storage = {0x0000000b, 0, 0, {0xc0,0,0,0,0,0,0,0x46}};
static const guid clsid_example = {0x12345678, 0x1234, 0x5678, {1,2,3,4,5,6,7,8}};
static const u16 path3[] = u"C:\\ole-witness3.cfb";
static const u16 path4[] = u"C:\\ole-witness4.cfb";
static const u16 malformed[] = u"C:\\ole-witness-invalid.cfb";
static const u16 missing[] = u"C:\\ole-witness-missing.cfb";
static u8 sample[4097];
enum { R = 0x10, RW = 0x12, CREATE = 0x1000, TRANS = 0x10000 };
#define OK(x, code) require((x) == 0, code)
#define ERR(x, expected, code) require((u32)(x) == (expected), code)
static void require(int condition, u32 code) { if (!condition) ExitProcess(code); }
static int equal(const void *a, const void *b, u32 count) {
    const u8 *x = a, *y = b;
    for (u32 i = 0; i < count; ++i) if (x[i] != y[i]) return 0;
    return 1;
}

static void check_raw(const u16 *path, u8 version) {
    u8 header[32]; u32 read = 0;
    static const u8 signature[] = {0xd0,0xcf,0x11,0xe0,0xa1,0xb1,0x1a,0xe1};
    u64 file = CreateFileW(path, 0x80000000u, 1, 0, 3, 0, 0);
    require(file != ~0ull, 50);
    require(ReadFile(file, header, sizeof header, &read, 0), 51);
    require(read == sizeof header && equal(header, signature, 8), 52);
    require(header[26] == version && header[27] == 0, 53);
    require(CloseHandle(file), 54);
}

static void populate(storage *root) {
    storage *outer = 0, *inner = 0;
    stream *data = 0, *clone = 0;
    u32 written = 0, got = 0;
    u64 position = 0;
    u8 byte = 0;
    void *same = 0;
    guid actual;
    OK(root->v->query(root, &iid_storage, &same), 1);
    require(same == root, 2);
    ((storage *)same)->v->release(same);
    OK(WriteClassStg(root, &clsid_example), 3);
    OK(ReadClassStg(root, &actual), 4);
    require(equal(&actual, &clsid_example, 16), 5);
    OK(root->v->create_storage(root, u"Outer", RW, 0, 0, &outer), 6);
    OK(outer->v->create_storage(outer, u"Inner", RW, 0, 0, &inner), 7);
    OK(inner->v->create_stream(inner, u"Éclair", RW, 0, 0, &data), 8);
    OK(data->v->write(data, sample, 4095, &written), 9);
    require(written == 4095, 10);
    OK(data->v->write(data, sample + 4095, 2, &written), 11);
    require(written == 2, 12);
    OK(data->v->size(data, 63), 13);
    OK(data->v->seek(data, 5, 0, &position), 14);
    require(position == 5, 15);
    OK(data->v->clone(data, &clone), 16);
    OK(clone->v->read(clone, &byte, 1, &got), 17);
    require(got == 1 && byte == sample[5], 18);
    OK(data->v->read(data, &byte, 1, &got), 19);
    require(got == 1 && byte == sample[5], 20);
    clone->v->release(clone);
    data->v->release(data);
    OK(inner->v->open_stream(inner, u"éCLAIR", 0, R, 0, &data), 21);
    ERR(data->v->write(data, sample, 1, &written), 0x80030005u, 22);
    data->v->release(data);
    ERR(inner->v->create_stream(inner, u"Éclair", RW, 0, 0, &data), 0x80030050u, 23);
    ERR(inner->v->create_stream(inner, u"12345678901234567890123456789012", RW, 0, 0, &data),
        0x800300fcu, 24);
    OK(inner->v->rename(inner, u"Éclair", u"Renamed"), 25);
    for (u32 i = 0; i < 40; ++i) {
        u16 name[] = {'N','0','0',0};
        name[1] += (u16)(i / 10); name[2] += (u16)(i % 10);
        OK(outer->v->create_stream(outer, name, RW, 0, 0, &data), 26);
        data->v->release(data);
    }
    OK(outer->v->destroy(outer, u"N00"), 27);
    enumerator *list = 0, *other = 0;
    OK(outer->v->enumerate(outer, 0, 0, 0, &list), 28);
    statstg stat;
    OK(list->v->next(list, 1, &stat, &got), 29);
    require(got == 1 && stat.name && stat.name[0] == 'N' &&
        stat.name[1] == '0' && stat.name[2] == '1', 30);
    CoTaskMemFree(stat.name);
    OK(list->v->clone(list, &other), 31);
    OK(other->v->next(other, 1, &stat, &got), 32);
    require(stat.name && stat.name[2] == '2', 33);
    CoTaskMemFree(stat.name);
    other->v->release(other);
    OK(list->v->reset(list), 34);
    OK(list->v->skip(list, 39), 35);
    OK(list->v->next(list, 1, &stat, &got), 36);
    require(stat.type == 1 && stat.name && stat.name[0] == 'I', 37);
    CoTaskMemFree(stat.name);
    ERR(list->v->next(list, 1, &stat, &got), 1, 38);
    require(got == 0, 39);
    list->v->release(list);
    inner->v->release(inner);
    outer->v->release(outer);
    OK(root->v->commit(root, 0), 40);
}

static void reopen_check(storage *root) {
    storage *outer = 0, *inner = 0;
    stream *data = 0;
    guid actual;
    statstg stat;
    u32 got = 0;
    u8 buffer[63];
    OK(ReadClassStg(root, &actual), 55);
    require(equal(&actual, &clsid_example, 16), 56);
    OK(root->v->open_storage(root, u"outer", 0, R, 0, 0, &outer), 57);
    OK(outer->v->open_storage(outer, u"inner", 0, R, 0, 0, &inner), 58);
    OK(inner->v->open_stream(inner, u"renamed", 0, R, 0, &data), 59);
    OK(data->v->stat(data, &stat, 1), 60);
    require(stat.type == 2 && stat.size == 63 && stat.name == 0, 61);
    OK(data->v->read(data, buffer, 63, &got), 62);
    require(got == 63 && equal(buffer, sample, 63), 63);
    data->v->release(data);
    inner->v->release(inner);
    outer->v->release(outer);
}

static void transaction(const u16 *path) {
    storage *root = 0;
    stream *data = 0;
    u32 count = 0;
    OK(StgOpenStorage(path, 0, RW | TRANS, 0, 0, &root), 64);
    OK(root->v->create_stream(root, u"Committed", RW, 0, 0, &data), 65);
    OK(data->v->write(data, sample, 1, &count), 66);
    data->v->release(data);
    OK(root->v->commit(root, 0), 67);
    OK(root->v->create_stream(root, u"Aborted", RW, 0, 0, &data), 68);
    OK(data->v->write(data, sample, 2, &count), 69);
    OK(root->v->revert(root), 70);
    ERR(data->v->write(data, sample, 1, &count), 0x80030102u, 71);
    data->v->release(data);
    root->v->release(root);
    OK(StgOpenStorage(path, 0, R, 0, 0, &root), 72);
    OK(root->v->open_stream(root, u"Committed", 0, R, 0, &data), 73);
    data->v->release(data);
    ERR(root->v->open_stream(root, u"Aborted", 0, R, 0, &data), 0x80030002u, 74);
    root->v->release(root);
}

void entry(void) {
    for (u32 i = 0; i < sizeof sample; ++i) sample[i] = (u8)(i % 251);
    storage *root = 0;
    OK(StgCreateDocfile(path3, RW | CREATE, 0, &root), 75);
    populate(root);
    root->v->release(root);
    check_raw(path3, 3);
    OK(StgIsStorageFile(path3), 76);
    ERR(StgCreateDocfile(path3, RW, 0, &root), 0x80030050u, 77);
    OK(StgOpenStorage(path3, 0, R, 0, 0, &root), 78);
    reopen_check(root);
    root->v->release(root);
    transaction(path3);

    stgoptions options = {1, 0, 4096, 0};
    OK(StgCreateStorageEx(path4, RW | CREATE, 5, 0, &options, 0, &iid_storage,
        (void **)&root), 79);
    populate(root);
    root->v->release(root);
    check_raw(path4, 4);
    OK(StgOpenStorageEx(path4, R, 4, 0, 0, 0, &iid_storage, (void **)&root), 80);
    reopen_check(root);
    root->v->release(root);

    lockbytes *bytes = 0;
    u64 memory_handle = 0;
    OK(CreateILockBytesOnHGlobal(0, 1, &bytes), 81);
    OK(GetHGlobalFromILockBytes(bytes, &memory_handle), 82);
    require(memory_handle != 0, 83);
    OK(StgCreateDocfileOnILockBytes(bytes, RW | CREATE, 0, &root), 84);
    populate(root);
    root->v->release(root);
    OK(StgIsStorageILockBytes(bytes), 85);
    OK(StgOpenStorageOnILockBytes(bytes, 0, R, 0, 0, &root), 86);
    reopen_check(root);
    root->v->release(root);
    // Invalid allocation chain is refused without trusting the corrupted sector index.
    u32 directory_sector=0, fat_sector=0, transferred=0;
    OK(bytes->v->read(bytes, 48, &directory_sector, 4, &transferred), 92);
    require(transferred == 4 && directory_sector < 128, 93);
    OK(bytes->v->read(bytes, 76, &fat_sector, 4, &transferred), 94);
    require(transferred == 4, 95);
    OK(bytes->v->write(bytes, (u64)(fat_sector+1)*512 + (u64)directory_sector*4,
       &directory_sector, 4, &transferred), 96);
    require(transferred == 4, 97);
    ERR(StgOpenStorageOnILockBytes(bytes, 0, R, 0, 0, &root), 0x800300fbu, 98);
    bytes->v->release(bytes);

    ERR(StgOpenStorage(missing, 0, R, 0, 0, &root), 0x80030002u, 87);
    u64 file = CreateFileW(malformed, 0x40000000u, 0, 0, 2, 0, 0);
    require(file != ~0ull, 88);
    u32 count = 0;
    require(WriteFile(file, "invalid", 7, &count, 0) && count == 7, 89);
    require(CloseHandle(file), 90);
    ERR(StgOpenStorage(malformed, 0, R, 0, 0, &root), 0x800300fbu, 91);
    ExitProcess(0);
}

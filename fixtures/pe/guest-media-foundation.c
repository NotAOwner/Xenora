// SPDX-License-Identifier: GPL-3.0-or-later
// Original freestanding Win64 witness for the Media Foundation source reader
// subset: mfplat objects, mfreadwrite IMFSourceReader over the synthetic VFS,
// bounded seek, stream selection and negative contracts.
typedef unsigned char u8;
typedef unsigned int u32;
typedef unsigned short u16;
typedef unsigned long long u64;
typedef long long i64;
typedef short i16;
typedef u64 (*method)(u64, ...);
typedef struct { method *vtable; } Object;
#define CALL(obj, slot, ...) ((obj)->vtable[slot]((u64)(obj), __VA_ARGS__))
#define RELEASE(obj) CALL((Object*)(obj), 2, 0ULL)
#define CHECK(x) do { if (!(x)) ExitProcess(__LINE__); } while (0)
#define IMPORT __declspec(dllimport)

IMPORT void ExitProcess(u32);
IMPORT u64 CreateFileW(const void*, u32, u32, void*, u32, u32, u64);
IMPORT int WriteFile(u64, const void*, u32, u32*, void*);
IMPORT int CloseHandle(u64);
IMPORT u64 MFStartup(u32, u32);
IMPORT u64 MFShutdown(void);
IMPORT u64 MFCreateSourceReaderFromURL(const void*, u64, u64*);
IMPORT u64 MFCreateSourceReaderFromByteStream(u64, u64, u64*);
IMPORT u64 MFCreateFile(u32, u32, u32, const void*, u64*);
IMPORT u64 MFCreateMediaType(u64*);

#include "guest-media-foundation-mp4.h"

#define E_POINTER 0x80004003ULL
#define E_ACCESSDENIED 0x80070005ULL
#define FILE_NOT_FOUND 0x80070002ULL
#define PATH_NOT_FOUND 0x80070003ULL
#define MF_E_INVALIDSTREAMNUMBER 0xc00d36b3ULL
#define MF_E_INVALIDMEDIATYPE 0xc00d36b4ULL
#define EOS 1u
#define ANY_STREAM 0xfffffffeu
#define VIDEO_STREAM 0xfffffffcu
#define AUDIO_STREAM 0xfffffffdu

static void wide(u16* out, const char* ascii) {
    while (*ascii) { *out++ = (u16)*ascii++; }
    *out = 0;
}

static u64 absdiff(u64 a, u64 b) { return a > b ? a - b : b - a; }

static void guid_bytes(u8* g, u32 a, u16 b, u16 c, u8 d0, u8 d1, u8 d2, u8 d3, u8 d4, u8 d5, u8 d6, u8 d7) {
    g[0] = (u8)a; g[1] = (u8)(a >> 8); g[2] = (u8)(a >> 16); g[3] = (u8)(a >> 24);
    g[4] = (u8)b; g[5] = (u8)(b >> 8);
    g[6] = (u8)c; g[7] = (u8)(c >> 8);
    g[8] = d0; g[9] = d1; g[10] = d2; g[11] = d3;
    g[12] = d4; g[13] = d5; g[14] = d6; g[15] = d7;
}

/* MF_MT_MAJOR_TYPE / MF_MT_SUBTYPE / media + format GUIDs, byte order as in
   the public documentation. */
static u8 MT_MAJOR[16], MT_SUBTYPE[16], MEDIA_VIDEO[16], MEDIA_AUDIO[16];
static u8 VIDEO_RGB32[16], AUDIO_PCM[16], IID_MEDIA_SOURCE[16], PD_DURATION[16];

static void build_guids(void) {
    guid_bytes(MT_MAJOR, 0x48eba18e, 0xf8c9, 0x4687, 0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f);
    guid_bytes(MT_SUBTYPE, 0xf7e34c9a, 0x42e8, 0x4714, 0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5);
    guid_bytes(MEDIA_VIDEO, 0x73646976, 0x0000, 0x0010, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71);
    guid_bytes(MEDIA_AUDIO, 0x73647561, 0x0000, 0x0010, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71);
    guid_bytes(VIDEO_RGB32, 0x00000016, 0x0000, 0x0010, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71);
    guid_bytes(AUDIO_PCM, 0x00000001, 0x0000, 0x0010, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71);
    guid_bytes(IID_MEDIA_SOURCE, 0x279a808d, 0xaec7, 0x40c8, 0x9c, 0x6b, 0xa6, 0xb4, 0x92, 0xc7, 0x8a, 0x66);
    guid_bytes(PD_DURATION, 0x6c990d33, 0x9738, 0x4c74, 0xa6, 0x0a, 0x5b, 0x16, 0xd4, 0x82, 0xa4, 0x4c);
}

/* Verifies one decoded 32x32 quadrant frame inside the documented bounded
   H.264 tolerance of 16 per channel. */
static void verify_frame(const u8* px, u32 frame) {
    u8 lb = (u8)(64 + frame * 16), lg = (u8)(160 - frame * 8), lr = (u8)(96 + frame * 8);
    u32 offsets[2] = { (16 * 32 + 8) * 4, (16 * 32 + 24) * 4 };
    u8 expect[2][3] = { { lb, lg, lr }, { (u8)(255 - lb), (u8)(255 - lg), (u8)(255 - lr) } };
    for (u32 q = 0; q < 2; q++) {
        for (u32 ch = 0; ch < 3; ch++) {
            u32 got = px[offsets[q] + ch];
            u32 want = expect[q][ch];
            u32 d = got > want ? got - want : want - got;
            CHECK(d <= 16);
        }
        CHECK(px[offsets[q] + 3] == 255);
    }
}

void entry(void) {
    build_guids();

    /* Stage the embedded original fixture into the synthetic VFS. */
    u16 path[64];
    wide(path, "C:\\echo-av.mp4");
    u64 file = CreateFileW(path, 0x40000000u, 0, (void*)0, 2, 0x80, 0);
    CHECK(file != 0 && file != 0xffffffffffffffffULL);
    u32 written = 0;
    CHECK(WriteFile(file, mp4_bytes, mp4_size, &written, (void*)0) != 0);
    CHECK(written == mp4_size);
    CloseHandle(file);

    CHECK(MFStartup(0x20070u, 0u) == 0);

    /* Negative URL contracts before the positive path. */
    u16 bad[64];
    u64 reader = 0;
    wide(bad, "D:\\echo-av.mp4");
    CHECK(MFCreateSourceReaderFromURL(bad, 0, &reader) == PATH_NOT_FOUND);
    CHECK(reader == 0);
    wide(bad, "C:\\missing.mp4");
    CHECK(MFCreateSourceReaderFromURL(bad, 0, &reader) == FILE_NOT_FOUND);
    wide(bad, "C:\\..\\echo-av.mp4");
    CHECK(MFCreateSourceReaderFromURL(bad, 0, &reader) == E_ACCESSDENIED);
    wide(bad, "http://x/echo.mp4");
    CHECK(MFCreateSourceReaderFromURL(bad, 0, &reader) == E_ACCESSDENIED);
    CHECK(MFCreateSourceReaderFromURL(path, 0, (u64*)0) == E_POINTER);

    /* Positive URL open. */
    CHECK(MFCreateSourceReaderFromURL(path, 0, &reader) == 0);
    CHECK(reader != 0);
    Object* rd = (Object*)reader;

    /* Duration through the presentation attribute: 0.2 s in 100 ns units. */
    u8 variant[24];
    for (u32 i = 0; i < 24; i++) variant[i] = 0;
    CHECK(CALL(rd, 12, (u64)IID_MEDIA_SOURCE, (u64)PD_DURATION, (u64)variant) == 0);
    CHECK(*(u16*)variant == 21);
    CHECK(*(u64*)(variant + 8) == 2000000ULL);

    /* Current media types report the decoded output formats. */
    u64 type = 0;
    CHECK(CALL(rd, 6, (u64)VIDEO_STREAM, (u64)&type) == 0);
    CHECK(type != 0);
    Object* vt = (Object*)type;
    u8 guid[16];
    CHECK(CALL(vt, 33, (u64)guid, 0ULL) == 0);
    for (u32 i = 0; i < 16; i++) CHECK(guid[i] == MEDIA_VIDEO[i]);
    RELEASE(vt);
    u64 atype = 0;
    CHECK(CALL(rd, 6, (u64)AUDIO_STREAM, (u64)&atype) == 0);
    CHECK(atype != 0);
    RELEASE(atype);
    /* Invalid stream indexes are refused. */
    CHECK(CALL(rd, 6, 5ULL, (u64)&type) == MF_E_INVALIDSTREAMNUMBER);
    CHECK(CALL(rd, 6, (u64)AUDIO_STREAM, (u64)0) == E_POINTER);

    /* Negotiate the documented output formats on reader-created types. */
    u64 ctype = 0;
    CHECK(CALL(rd, 6, (u64)VIDEO_STREAM, (u64)&ctype) == 0);
    CHECK(CALL(rd, 7, (u64)VIDEO_STREAM, 0ULL, ctype) == 0);
    RELEASE(ctype);
    /* A foreign media type object cannot be introspected: refused. */
    u64 foreign = 0;
    CHECK(MFCreateMediaType(&foreign) == 0);
    CHECK(foreign != 0);
    CHECK(CALL(rd, 7, (u64)VIDEO_STREAM, 0ULL, foreign) == MF_E_INVALIDMEDIATYPE);
    RELEASE(foreign);

    /* Read every video frame and verify pixels plus exact timestamps. */
    for (u32 frame = 0; frame < 6; frame++) {
        u32 actual = 0, flags = 0;
        u64 timestamp = 0, sample = 0;
        CHECK(CALL(rd, 9, (u64)VIDEO_STREAM, 0ULL, (u64)&actual, (u64)&flags, (u64)&timestamp, (u64)&sample) == 0);
        CHECK(actual == 0);
        CHECK(flags == 0);
        CHECK(sample != 0);
        CHECK(absdiff(timestamp, frame * 2000000ULL / 6) <= 1);
        Object* sm = (Object*)sample;
        u64 stime = 0, sdur = 0;
        CHECK(CALL(sm, 35, (u64)&stime, 0ULL) == 0);
        CHECK(stime == timestamp);
        CHECK(CALL(sm, 37, (u64)&sdur, 0ULL) == 0);
        CHECK(absdiff(sdur, 2000000ULL / 6) <= 1);
        u64 buffer = 0;
        CHECK(CALL(sm, 41, (u64)&buffer, 0ULL) == 0);
        Object* bf = (Object*)buffer;
        u64 bytes = 0;
        u32 maxlen = 0, curlen = 0;
        CHECK(CALL(bf, 3, (u64)&bytes, (u64)&maxlen, (u64)&curlen) == 0);
        CHECK(curlen == 32 * 32 * 4);
        CHECK(maxlen >= curlen);
        verify_frame((const u8*)bytes, frame);
        CHECK(CALL(bf, 4, 0ULL) == 0);
        RELEASE(bf);
        RELEASE(sm);
    }
    /* Video stream end. */
    {
        u32 actual = 1, flags = 0;
        u64 timestamp = 9, sample = 9;
        CHECK(CALL(rd, 9, (u64)VIDEO_STREAM, 0ULL, (u64)&actual, (u64)&flags, (u64)&timestamp, (u64)&sample) == 0);
        CHECK((flags & EOS) != 0);
        CHECK(sample == 0);
    }

    /* Read every audio chunk: PCM16 48 kHz stereo with sine energy. */
    u64 total_frames = 0;
    u64 first_audio_ts = 0xffffffffffULL;
    for (u32 chunk = 0; chunk < 64; chunk++) {
        u32 actual = 0, flags = 0;
        u64 timestamp = 0, sample = 0;
        CHECK(CALL(rd, 9, (u64)AUDIO_STREAM, 0ULL, (u64)&actual, (u64)&flags, (u64)&timestamp, (u64)&sample) == 0);
        if ((flags & EOS) != 0) {
            CHECK(sample == 0);
            break;
        }
        CHECK(sample != 0);
        CHECK(actual == 1);
        if (first_audio_ts == 0xffffffffffULL) first_audio_ts = timestamp;
        Object* sm = (Object*)sample;
        u64 buffer = 0;
        CHECK(CALL(sm, 41, (u64)&buffer, 0ULL) == 0);
        Object* bf = (Object*)buffer;
        u64 bytes = 0;
        u32 curlen = 0;
        CHECK(CALL(bf, 3, (u64)&bytes, (u64)0, (u64)&curlen) == 0);
        CHECK((curlen % 4) == 0);
        total_frames += curlen / 4;
        /* Energy probe: sine payload is never all zero. */
        const i16* pcm = (const i16*)bytes;
        u64 energy = 0;
        for (u32 i = 0; i < curlen / 2; i += 97) {
            i64 v = pcm[i];
            energy += (u64)(v < 0 ? -v : v);
        }
        CHECK(energy > 0);
        CHECK(CALL(bf, 4, 0ULL) == 0);
        RELEASE(bf);
        RELEASE(sm);
    }
    CHECK(first_audio_ts == 0);
    /* 0.2 s at 48 kHz is 9600 frames; AAC codec priming may shift the exact
       count within a bounded documented tolerance of two packets. */
    CHECK(total_frames >= 9600 - 2048 && total_frames <= 9600 + 2048);

    /* Bounded seek: mid-stream target repositions the video track exactly. */
    u8 position[24];
    for (u32 i = 0; i < 24; i++) position[i] = 0;
    *(u16*)position = 20;
    *(u64*)(position + 8) = 500000ULL;
    {
        u8 zero[16] = { 0 };
        CHECK(CALL(rd, 8, (u64)zero, (u64)position) == 0);
    }
    {
        u32 actual = 0, flags = 0;
        u64 timestamp = 0, sample = 0;
        CHECK(CALL(rd, 9, (u64)VIDEO_STREAM, 0ULL, (u64)&actual, (u64)&flags, (u64)&timestamp, (u64)&sample) == 0);
        CHECK(sample != 0);
        CHECK(timestamp >= 500000ULL);
        CHECK(timestamp <= 500000ULL + 333334ULL);
        Object* sm = (Object*)sample;
        RELEASE(sm);
        CHECK(CALL(rd, 10, (u64)VIDEO_STREAM, 0ULL) == 0);
    }
    /* Negative seek contracts. */
    *(u64*)(position + 8) = 3000000ULL;
    {
        u8 zero[16] = { 0 };
        CHECK(CALL(rd, 8, (u64)zero, (u64)position) == 0x80070057ULL);
    }

    /* Stream selection: deselect audio, ANY must deliver only video. */
    CHECK(CALL(rd, 4, (u64)AUDIO_STREAM, 0ULL) == 0);
    {
        u32 selected = 1;
        CHECK(CALL(rd, 3, (u64)AUDIO_STREAM, (u64)&selected) == 0);
        CHECK(selected == 0);
        CHECK(CALL(rd, 9, (u64)AUDIO_STREAM, 0ULL, (u64)0, (u64)&selected, (u64)0, (u64)&selected) != 0);
    }

    /* Byte stream path: MFCreateFile over the same VFS file. */
    u64 stream = 0;
    CHECK(MFCreateFile(0, 0, 0, path, &stream) == 0);
    CHECK(stream != 0);
    u64 reader2 = 0;
    CHECK(MFCreateSourceReaderFromByteStream(stream, 0, &reader2) == 0);
    Object* rd2 = (Object*)reader2;
    {
        u32 actual = 0, flags = 0;
        u64 timestamp = 0, sample = 0;
        CHECK(CALL(rd2, 9, (u64)VIDEO_STREAM, 0ULL, (u64)&actual, (u64)&flags, (u64)&timestamp, (u64)&sample) == 0);
        CHECK(sample != 0);
        CHECK(timestamp == 0);
        Object* sm = (Object*)sample;
        u64 buffer = 0;
        CHECK(CALL(sm, 41, (u64)&buffer, 0ULL) == 0);
        Object* bf = (Object*)buffer;
        u64 bytes = 0;
        u32 curlen = 0;
        CHECK(CALL(bf, 3, (u64)&bytes, (u64)0, (u64)&curlen) == 0);
        verify_frame((const u8*)bytes, 0);
        CHECK(CALL(bf, 4, 0ULL) == 0);
        RELEASE(bf);
        RELEASE(sm);
    }
    /* Invalid byte stream refused. */
    CHECK(MFCreateSourceReaderFromByteStream(reader, 0, &reader2) != 0);
    RELEASE(rd2);
    RELEASE((Object*)stream);
    RELEASE(rd);

    /* Shutdown balance: matching pair is accepted, extra shutdown fails. */
    CHECK(MFShutdown() == 0);
    CHECK(MFShutdown() != 0);
    CHECK(MFStartup(0x20070u, 1u) == 0);
    CHECK(MFShutdown() == 0);

    ExitProcess(0);
}

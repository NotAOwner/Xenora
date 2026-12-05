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
int _fltused = 0;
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
IMPORT void Sleep(u32);
IMPORT u16 RegisterClassExW(const void*);
IMPORT u64 CreateWindowExW(u32,const void*,const void*,u32,int,int,int,int,u64,u64,u64,void*);
IMPORT i64 DefWindowProcW(u64,u32,u64,i64);
IMPORT u32 DestroyWindow(u64);
IMPORT u32 CreateDXGIFactory2(u32,const void*,u64*);
IMPORT u32 CoInitializeEx(u64,u32);
IMPORT void CoUninitialize(void);
IMPORT u32 CoCreateInstance(const void*,u64,u32,const void*,u64*);
IMPORT void CoTaskMemFree(u64);
IMPORT u32 XenoraCreateDevice(u64*);
IMPORT u32 XenoraCreateCommandQueue(u64,u32,u64*);
IMPORT u32 XenoraCreateCommandAllocator(u64,u32,u64*);
IMPORT u32 XenoraCreateCommandList(u64,u64,u32,u64*);
IMPORT u32 XenoraCreateBuffer(u64,u64,u64,u64*);
IMPORT u32 XenoraCreateTexture2D(u64,u32,u32,u32,u64,u64*);
IMPORT u32 XenoraCreateDescriptorHeap(u64,u32,u32,u64*);
IMPORT u32 XenoraCreateShaderResourceView(u64,u64,u32,u64,u32);
IMPORT u32 XenoraCreateSampler(u64,u64,u32,u32,u32,u32,u32);
IMPORT u32 XenoraCreateRootSignature(u64,u32,u32,u64*);
IMPORT u32 XenoraCreateTranslatedPipelineState(u64,u64,u64,u32,u64,u32,u64,u64*);
IMPORT u32 XenoraSetDescriptorHeaps(u64,u64,u64);
IMPORT u32 XenoraSetGraphicsRootSignature(u64,u64);
IMPORT u32 XenoraSetGraphicsRootDescriptorTable(u64,u32,u64,u32);
IMPORT u32 XenoraSetViewport(u64,u32,u32);
IMPORT u32 XenoraSetVertexBuffer(u64,u32,u64,u64,u64);
IMPORT u32 XenoraSetIndexBuffer(u64,u64,u64,u32);
IMPORT u32 XenoraDrawIndexed(u64,u32,u32,u64);
IMPORT u32 XenoraSetTranslatedRenderTargets(u64,u64,u32);
IMPORT u32 XenoraSetPipelineState(u64,u64);
IMPORT u32 XenoraSetTranslatedConstantBuffer(u64,u32,u32,u64,u32);
IMPORT u32 XenoraDraw(u64,u32,u32,u32);
IMPORT u32 XenoraCloseCommandList(u64);
IMPORT u32 XenoraExecuteCommandLists(u64,u64);
IMPORT u32 XenoraDestroyCommandList(u64);
IMPORT u32 XenoraDestroyCommandQueue(u64);
IMPORT u32 XenoraDestroyResource(u64);

#include "translated-shaders.h"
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


/* ---- DXGI/WASAPI composition of the decoded AV payload ---- */

struct WindowClass {
    u32 size, style;
    i64 (*proc)(u64,u32,u64,i64);
    int class_extra, window_extra;
    u64 instance, icon, cursor, background;
    const u16 *menu_name, *class_name;
    u64 small_icon;
};
struct SwapDesc { u32 width,height,format,stereo,samples,quality,usage,count,scaling,effect,alpha,flags; };
struct ColorState { u32 mask, enable, source_rgb, dest_rgb, rgb_op, source_a, dest_a, alpha_op; };
struct FaceState { u32 compare, fail, depth_fail, pass; };
struct PipelineConfig {
    u32 count, depth_compare, depth_write, stencil_enable, read_mask, write_mask, ccw, reserved;
    struct ColorState colors[4];
    struct FaceState front, back;
};
struct TargetBinding { u64 target; u32 load, clear; };
static i64 composition_window_proc(u64 hwnd,u32 id,u64 wp,i64 lp) {
    return DefWindowProcW(hwnd,id,wp,lp);
}
static const struct PipelineConfig composition_pipeline = {
    .count=1, .depth_compare=8, .depth_write=0, .stencil_enable=0,
    .colors={{.mask=15}},
};
__declspec(align(256)) static const float composition_mvp[64] = {[0]=1,[5]=1,[10]=1,[15]=1};

/* Fullscreen triangle, float4 position + float4 uv per vertex, UVs spanning
   the decoded 32x32 texture so every rendered pixel samples it. */
static float composition_vertices[3*8];
static const u16 composition_indices[3] = {0, 1, 2};
static void build_composition_vertices(void) {
    static const float v[3*8] = {
        -1.f, 1.f, 0.5f, 1.f, 0.f, 0.f, 0.f, 0.f,
        -1.f, -3.f, 0.5f, 1.f, 0.f, 2.f, 0.f, 0.f,
        3.f, 1.f, 0.5f, 1.f, 2.f, 0.f, 0.f, 0.f,
    };
    for (u32 i = 0; i < 24; i++) composition_vertices[i] = v[i];
}

/* BGRA decoded payload swizzled into RGBA byte order for format 28. */
static u8 swizzled_frame[32*32*4];

static void compose_av(void) {
    build_composition_vertices();
    static const u16 cls[] = {'M','F','A','V',0};
    static const struct WindowClass window_class = {.size=80,.proc=composition_window_proc,.class_name=cls};
    CHECK(RegisterClassExW(&window_class));
    u64 hwnd = CreateWindowExW(0, cls, cls, 0, 0, 0, 64, 64, 0, 0, 0, 0);
    CHECK(hwnd);

    static const u8 factory4[16] = {0x02,0xea,0xc6,0x1b,0x36,0xef,0x4f,0x46,0xbf,0x0c,0x21,0xca,0x39,0xe5,0x16,0x8a};
    u64 factory = 0;
    CHECK(CreateDXGIFactory2(0, factory4, &factory) == 0);
    Object* fac = (Object*)factory;
    u64 device, queue, allocator;
    CHECK(XenoraCreateDevice(&device) == 0);
    CHECK(XenoraCreateCommandQueue(device, 0, &queue) == 0);
    CHECK(XenoraCreateCommandAllocator(device, 0, &allocator) == 0);
    struct SwapDesc desc = {0,0,28,0,1,0,32,3,0,4,3,64};
    u64 chain = 0;
    CHECK(CALL(fac, 15, queue, hwnd, (u64)&desc, 0ULL, 0ULL, (u64)&chain) == 0);
    CHECK(chain != 0);

    u64 geometry, indices, srv_heap, sampler_heap, root, pipeline;
    CHECK(XenoraCreateBuffer(device, (u64)composition_vertices, sizeof(composition_vertices), &geometry) == 0);
    CHECK(XenoraCreateBuffer(device, (u64)composition_indices, sizeof(composition_indices), &indices) == 0);
    CHECK(XenoraCreateDescriptorHeap(device, 0, 1, &srv_heap) == 0);
    CHECK(XenoraCreateDescriptorHeap(device, 1, 1, &sampler_heap) == 0);
    CHECK(XenoraCreateSampler(device, sampler_heap, 0, 0, 1, 1, 1) == 0);
    CHECK(XenoraCreateRootSignature(device, 0, 1, &root) == 0);
    CHECK(XenoraCreateTranslatedPipelineState(device, root, (u64)mvp_vs, sizeof(mvp_vs),
                                              (u64)sample_ps, sizeof(sample_ps),
                                              (u64)&composition_pipeline, &pipeline) == 0);

    /* Fresh reader for the composition pass. */
    u16 path[64];
    wide(path, "C:\\echo-av.mp4");
    u64 reader3 = 0;
    CHECK(MFCreateSourceReaderFromURL(path, 0, &reader3) == 0);
    Object* rd3 = (Object*)reader3;

    /* Decode three frames, upload each as a sampled texture and present it. */
    for (u32 frame = 0; frame < 3; frame++) {
        u32 actual = 0, flags = 0;
        u64 timestamp = 0, sample = 0;
        CHECK(CALL(rd3, 9, (u64)VIDEO_STREAM, 0ULL, (u64)&actual, (u64)&flags, (u64)&timestamp, (u64)&sample) == 0);
        CHECK(sample != 0);
        Object* sm = (Object*)sample;
        u64 mbuf = 0;
        CHECK(CALL(sm, 41, (u64)&mbuf, 0ULL) == 0);
        Object* bf = (Object*)mbuf;
        u64 bytes = 0;
        u32 curlen = 0;
        CHECK(CALL(bf, 3, (u64)&bytes, (u64)0, (u64)&curlen) == 0);
        CHECK(curlen == 32*32*4);
        const u8* px = (const u8*)bytes;
        for (u32 i = 0; i < 32*32; i++) {
            swizzled_frame[i*4+0] = px[i*4+2];
            swizzled_frame[i*4+1] = px[i*4+1];
            swizzled_frame[i*4+2] = px[i*4+0];
            swizzled_frame[i*4+3] = 255;
        }
        CHECK(CALL(bf, 4, 0ULL) == 0);
        u64 texture = 0;
        CHECK(XenoraCreateTexture2D(device, 32, 32, 28, (u64)swizzled_frame, &texture) == 0);
        CHECK(texture != 0);
        CHECK(XenoraCreateShaderResourceView(device, srv_heap, 0, texture, 28) == 0);

        static const u8 surface_iid[16] = {0x6c,0xb5,0xfc,0xca,0xc3,0x6a,0x89,0x48,0xbf,0x47,0x9e,0x23,0xbb,0xd2,0x60,0xec};
        u64 backbuffer = 0;
        CHECK(CALL((Object*)chain, 9, (u64)frame % 3, (u64)surface_iid, (u64)&backbuffer) == 0);
        CHECK(backbuffer != 0);
        u64 list = 0;
        CHECK(XenoraCreateCommandList(device, allocator, 0, &list) == 0);
        CHECK(XenoraSetDescriptorHeaps(list, srv_heap, sampler_heap) == 0);
        CHECK(XenoraSetGraphicsRootSignature(list, root) == 0);
        CHECK(XenoraSetGraphicsRootDescriptorTable(list, 0, srv_heap, 0) == 0);
        CHECK(XenoraSetGraphicsRootDescriptorTable(list, 1, sampler_heap, 0) == 0);
        CHECK(XenoraSetViewport(list, 64, 64) == 0);
        CHECK(XenoraSetVertexBuffer(list, 0, geometry, 0, 32) == 0);
        CHECK(XenoraSetIndexBuffer(list, indices, 0, 57) == 0);
        struct TargetBinding binding[] = {{backbuffer, 1, 0xff000000u}};
        CHECK(XenoraSetTranslatedRenderTargets(list, (u64)binding, 1) == 0);
        CHECK(XenoraSetPipelineState(list, pipeline) == 0);
        CHECK(XenoraSetTranslatedConstantBuffer(list, 0, 0, (u64)composition_mvp, 256) == 0);
        CHECK(XenoraDrawIndexed(list, 3, 1, 0) == 0);
        CHECK(XenoraCloseCommandList(list) == 0);
        CHECK(XenoraExecuteCommandLists(queue, list) == 0);
        CHECK(XenoraDestroyCommandList(list) == 0);
        RELEASE(backbuffer);
        CHECK(CALL((Object*)chain, 8, 1ULL, 0ULL) == 0);
        u32 presented = 0;
        CHECK(CALL((Object*)chain, 17, (u64)&presented, 0ULL) == 0);
        CHECK(presented == frame + 1);
        CHECK(XenoraDestroyResource(texture) == 0);
        RELEASE(bf);
        RELEASE(sm);
    }

    /* Decode the audio track and render it through WASAPI as float32. */
    static const u8 clsid_enum[16] = {0x95,0x03,0xde,0xbc,0x2f,0xe5,0x7c,0x46,0x8e,0x3d,0xc4,0x57,0x92,0x91,0x69,0x2e};
    static const u8 iid_enum[16] = {0xd2,0x64,0x56,0xa9,0x14,0x96,0x35,0x4f,0xa7,0x46,0xde,0x8d,0xb6,0x36,0x17,0xe6};
    static const u8 iid_client[16] = {0x4c,0xad,0xb9,0x1c,0xfa,0xdb,0x32,0x4c,0xb1,0x78,0xc2,0xf5,0x68,0xa7,0x03,0xb2};
    static const u8 iid_render[16] = {0xfc,0xac,0x94,0xf2,0x46,0x31,0x83,0x44,0xa7,0xbf,0xad,0xdc,0xa7,0xc2,0x60,0xe2};
    CHECK(CoInitializeEx(0, 0) == 0);
    u64 enumerator = 0, mmdevice = 0, client = 0, render = 0;
    CHECK(CoCreateInstance(clsid_enum, 0, 1, iid_enum, &enumerator) == 0);
    CHECK(CALL((Object*)enumerator, 4, 0ULL, 0ULL, (u64)&mmdevice) == 0);
    CHECK(CALL((Object*)mmdevice, 3, (u64)iid_client, 1ULL, 0ULL, (u64)&client) == 0);
    u64 mixformat = 0;
    CHECK(CALL((Object*)client, 8, (u64)&mixformat, 0ULL) == 0);
    CHECK(mixformat != 0);
    CHECK(CALL((Object*)client, 3, 0ULL, 0ULL, 100000ULL, 0ULL, mixformat, 0ULL) == 0);
    CoTaskMemFree(mixformat);
    u32 capacity = 0;
    CHECK(CALL((Object*)client, 4, (u64)&capacity, 0ULL) == 0);
    CHECK(capacity == 480);
    CHECK(CALL((Object*)client, 14, (u64)iid_render, (u64)&render) == 0);

    /* Fill the render buffer in bounded pieces from decoded PCM16 chunks. */
    u32 fills = 0;
    u64 audio_bytes_total = 0;
    CHECK(CALL((Object*)client, 10, 0ULL) == 0);
    for (u32 iter = 0; iter < 200 && fills < 4; iter++) {
        u32 padding = 0;
        CHECK(CALL((Object*)client, 6, (u64)&padding, 0ULL) == 0);
        u32 room = capacity - padding;
        if (room == 0) {
            Sleep(2);
            continue;
        }
        /* Decode one audio chunk. */
        u32 actual = 0, aflags = 0;
        u64 ats = 0, asample = 0;
        CHECK(CALL(rd3, 9, (u64)AUDIO_STREAM, 0ULL, (u64)&actual, (u64)&aflags, (u64)&ats, (u64)&asample) == 0);
        if ((aflags & EOS) != 0) break;
        CHECK(asample != 0);
        Object* asmpl = (Object*)asample;
        u64 abuf = 0;
        CHECK(CALL(asmpl, 41, (u64)&abuf, 0ULL) == 0);
        Object* ab = (Object*)abuf;
        u64 abytes = 0;
        u32 alen = 0;
        CHECK(CALL(ab, 3, (u64)&abytes, (u64)0, (u64)&alen) == 0);
        const i16* pcm16 = (const i16*)abytes;
        u32 frames_available = alen / 4;
        u32 frames = frames_available < room ? frames_available : room;
        if (frames == 0) {
            CHECK(CALL(ab, 4, 0ULL) == 0);
            RELEASE(ab);
            RELEASE(asmpl);
            break;
        }
        u64 dest = 0;
        CHECK(CALL((Object*)render, 3, (u64)frames, (u64)&dest) == 0);
        CHECK(dest != 0);
        float* out_pcm = (float*)dest;
        for (u32 i = 0; i < frames * 2; i++) {
            out_pcm[i] = (float)pcm16[i] / 32768.0f;
        }
        CHECK(CALL((Object*)render, 4, (u64)frames, 0ULL) == 0);
        audio_bytes_total += frames;
        fills++;
        CHECK(CALL(ab, 4, 0ULL) == 0);
        RELEASE(ab);
        RELEASE(asmpl);
    }
    CHECK(fills >= 2);
    CHECK(audio_bytes_total > 0);
    Sleep(20);
    CHECK(CALL((Object*)client, 11, 0ULL) == 0);
    CHECK(CALL((Object*)render, 2, 0ULL) == 0);
    CHECK(CALL((Object*)client, 2, 0ULL) == 0);
    CHECK(CALL((Object*)mmdevice, 2, 0ULL) == 0);
    CHECK(CALL((Object*)enumerator, 2, 0ULL) == 0);
    CoUninitialize();

    RELEASE(rd3);
    CHECK(DestroyWindow(hwnd));
    CHECK(RELEASE((Object*)chain) == 0);
    CHECK(XenoraDestroyCommandQueue(queue) == 0);
    RELEASE(fac);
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

    /* Composition: decoded frames presented through DXGI, audio rendered
       through WASAPI, proving the interfaces compose in one guest binary. */
    compose_av();

    /* Shutdown balance: matching pair is accepted, extra shutdown fails. */
    CHECK(MFShutdown() == 0);
    CHECK(MFShutdown() != 0);
    CHECK(MFStartup(0x20070u, 1u) == 0);
    CHECK(MFShutdown() == 0);

    ExitProcess(0);
}

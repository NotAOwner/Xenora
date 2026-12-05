// SPDX-License-Identifier: GPL-3.0-or-later

// Original freestanding PE32+ witness for DirectStorage GDeflate streaming
// into xenora_graphics.dll GPU resources. The guest streams vertices+indices
// and a texture mip chain from synthetic-VFS files through the public
// DSTORAGE_REQUEST destination types BUFFER, TEXTURE_REGION and
// MULTIPLE_SUBRESOURCES, orders a fence signal and an event behind the
// requests, then consumes the streamed resources in one translated RDNA2
// indexed draw and verifies exact pixels. Xenora models no ID3D12Resource or
// ID3D12Fence COM objects: the destination Resource fields and the
// EnqueueSignal fence argument carry the opaque xenora_graphics.dll handle
// values exactly as the guest received them.

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef int i32;
typedef signed char i8;

#define IMPORT __declspec(dllimport)
#define CHECK(condition) do { if (!(condition)) ExitProcess(__LINE__); } while (0)
#define STATIC_ASSERT(name, expression) typedef char name[(expression) ? 1 : -1]

struct Guid;
IMPORT i32 DStorageGetFactory(const struct Guid *riid, void **ppv);
IMPORT u64 CreateFileW(const u16 *path, u32 access, u32 share, void *security,
                       u32 disposition, u32 flags, u64 template);
IMPORT i32 WriteFile(u64 file, const void *buffer, u32 length, u32 *written,
                     void *overlapped);
IMPORT i32 CloseHandle(u64 handle);
IMPORT u64 CreateEventW(void *attributes, i32 manual_reset, i32 initial_state,
                        const u16 *name);
IMPORT u32 WaitForSingleObject(u64 handle, u32 milliseconds);
IMPORT __declspec(noreturn) void ExitProcess(u32 status);

IMPORT u32 XenoraCreateDevice(u64 *out);
IMPORT u32 XenoraCreateCommandQueue(u64 device, u32 type, u64 *out);
IMPORT u32 XenoraCreateCommandAllocator(u64 device, u32 type, u64 *out);
IMPORT u32 XenoraCreateCommandList(u64 device, u64 allocator, u32 type, u64 *out);
IMPORT u32 XenoraCreateBuffer(u64 device, u64 address, u64 bytes, u64 *out);
IMPORT u32 XenoraCreateRenderTarget(u64 device, u32 width, u32 height, u64 *out);
IMPORT u32 XenoraCreateTexture2DFromDesc(u64 device, u64 desc, u64 *out);
IMPORT u32 XenoraCreateDescriptorHeap(u64 device, u32 type, u32 count, u64 *out);
IMPORT u32 XenoraCreateShaderResourceView(u64 device, u64 heap, u32 slot, u64 resource, u32 format);
IMPORT u32 XenoraCreateSampler(u64 device, u64 heap, u32 slot, u32 filter, u32 u, u32 v, u32 w);
IMPORT u32 XenoraCreateRootSignature(u64 device, u32 srv, u32 sampler, u64 *out);
IMPORT u32 XenoraCreateTranslatedPipelineState(u64 device, u64 root, u64 vs, u32 vs_len, u64 ps, u32 ps_len, u64 config, u64 *out);
IMPORT u32 XenoraCreateFence(u64 device, u64 initial, u64 *out);
IMPORT u32 XenoraGetFenceCompletedValue(u64 fence, u64 *out);
IMPORT u32 XenoraDestroyFence(u64 fence);
IMPORT u32 XenoraDestroyResource(u64 resource);
IMPORT u32 XenoraSetDescriptorHeaps(u64 list, u64 srv, u64 sampler);
IMPORT u32 XenoraSetGraphicsRootSignature(u64 list, u64 root);
IMPORT u32 XenoraSetGraphicsRootDescriptorTable(u64 list, u32 parameter, u64 heap, u32 slot);
IMPORT u32 XenoraSetPipelineState(u64 list, u64 pipeline);
IMPORT u32 XenoraSetTranslatedRenderTargets(u64 list, u64 bindings, u32 count);
IMPORT u32 XenoraSetTranslatedConstantBuffer(u64 list, u32 stage, u32 slot, u64 address, u32 bytes);
IMPORT u32 XenoraSetVertexBuffer(u64 list, u32 slot, u64 resource, u64 offset, u64 stride);
IMPORT u32 XenoraSetIndexBuffer(u64 list, u64 resource, u64 offset, u32 format);
IMPORT u32 XenoraSetViewport(u64 list, u32 width, u32 height);
IMPORT u32 XenoraDrawIndexed(u64 list, u32 count, u32 instances, u64 start);
IMPORT u32 XenoraCloseCommandList(u64 list);
IMPORT u32 XenoraExecuteCommandLists(u64 queue, u64 list);
IMPORT u32 XenoraReadbackResource(u64 resource, u64 address, u64 bytes);

#define S_OK 0
#define E_INVALIDARG 0x80070057u
#define E_DSTORAGE_DECOMPRESSION_ERROR 0x89240030u
#define WAIT_OBJECT_0 0
#define GENERIC_READ_WRITE 0xc0000000u
#define CREATE_ALWAYS 2u
#define WIDTH 4u
#define HEIGHT 3u
#define PIXELS (WIDTH * HEIGHT)
#define RGBA(r,g,b,a) ((u32)(r) | ((u32)(g) << 8) | ((u32)(b) << 16) | ((u32)(a) << 24))

struct Guid {
    u32 data1;
    u16 data2;
    u16 data3;
    u8 data4[8];
};

static const struct Guid IID_FACTORY = {
    0x6924ea0c, 0xc3cd, 0x4826,
    {0xb1, 0x0a, 0xf6, 0x4f, 0x4e, 0xd9, 0x27, 0xc1}};
static const struct Guid IID_QUEUE1 = {
    0xdd2f482c, 0x5eff, 0x41e8,
    {0x9c, 0x9e, 0xd2, 0x37, 0x4b, 0x27, 0x81, 0x28}};
static const struct Guid IID_FILE = {
    0x5de95e7b, 0x955a, 0x4868,
    {0xa7, 0x3c, 0x24, 0x3b, 0x29, 0xf4, 0xb8, 0xda}};
static const struct Guid IID_STATUS = {
    0x82397587, 0x7cd5, 0x453b,
    {0xa0, 0x2e, 0x31, 0x37, 0x9b, 0xd6, 0x46, 0x56}};

struct QueueDesc {
    u64 source_type;
    u16 capacity;
    i8 priority;
    u8 padding[5];
    const char *name;
    void *device;
};

union Source {
    struct {
        void *source;
        u64 offset;
        u32 size;
        u32 padding;
    } file;
    struct {
        const void *source;
        u32 size;
        u32 padding;
    } memory;
};

union Destination {
    struct {
        void *buffer;
        u32 size;
        u32 padding;
        u8 reserved[40];
    } memory;
    struct {
        u64 resource;
        u64 offset;
        u32 size;
        u32 padding;
        u8 reserved[32];
    } buffer;
    struct {
        u64 resource;
        u32 subresource;
        u32 left;
        u32 top;
        u32 front;
        u32 right;
        u32 bottom;
        u32 back;
        u8 reserved[20];
    } texture_region;
    struct {
        u64 resource;
        u32 first_subresource;
        u8 reserved[44];
    } multiple;
};
STATIC_ASSERT(destination_union_size, sizeof(union Destination) == 56);

struct Request {
    u64 options_compression;
    u64 options_types;
    union Source source;
    union Destination destination;
    u32 uncompressed_size;
    u32 padding;
    u64 cancellation_tag;
    const char *name;
};
STATIC_ASSERT(request_size, sizeof(struct Request) == 120);

struct ErrorRecord {
    u32 failure_count;
    u32 padding;
    i32 hresult;
    i32 command_type;
    u8 parameters[704];
};

struct Factory { const void *vtbl; };
struct Queue { const void *vtbl; };
struct File { const void *vtbl; };
struct Status { const void *vtbl; };

struct FactoryVtbl {
    i32 (*QueryInterface)(struct Factory *, const struct Guid *, void **);
    u32 (*AddRef)(struct Factory *);
    u32 (*Release)(struct Factory *);
    i32 (*CreateQueue)(struct Factory *, const struct QueueDesc *, const struct Guid *, void **);
    i32 (*OpenFile)(struct Factory *, const u16 *, const struct Guid *, void **);
    i32 (*CreateStatusArray)(struct Factory *, u32, const char *, const struct Guid *, void **);
    void (*SetDebugFlags)(struct Factory *, u32);
    i32 (*SetStagingBufferSize)(struct Factory *, u32);
};
struct QueueVtbl {
    i32 (*QueryInterface)(struct Queue *, const struct Guid *, void **);
    u32 (*AddRef)(struct Queue *);
    u32 (*Release)(struct Queue *);
    void (*EnqueueRequest)(struct Queue *, const struct Request *);
    void (*EnqueueStatus)(struct Queue *, struct Status *, u32);
    void (*EnqueueSignal)(struct Queue *, void *, u64);
    void (*Submit)(struct Queue *);
    void (*CancelRequestsWithTag)(struct Queue *, u64, u64);
    void (*Close)(struct Queue *);
    u64 (*GetErrorEvent)(struct Queue *);
    void (*RetrieveErrorRecord)(struct Queue *, struct ErrorRecord *);
    void (*Query)(struct Queue *, void *);
    void (*EnqueueSetEvent)(struct Queue *, u64);
};
struct FileVtbl {
    i32 (*QueryInterface)(struct File *, const struct Guid *, void **);
    u32 (*AddRef)(struct File *);
    u32 (*Release)(struct File *);
    void (*Close)(struct File *);
    i32 (*GetFileInformation)(struct File *, void *);
};
struct StatusVtbl {
    i32 (*QueryInterface)(struct Status *, const struct Guid *, void **);
    u32 (*AddRef)(struct Status *);
    u32 (*Release)(struct Status *);
    u8 (*IsComplete)(struct Status *, u32);
    i32 (*GetHResult)(struct Status *, u32);
};

#include "translated-shaders.h"
#include "dstorage-gpu-vectors.h"

// The streamed plaintext expectations, authored independently of the
// generator: positions of one fullscreen triangle with the texture
// coordinate of texel (0, 0) of the 4x4 mip zero, followed by u16 indices.
static const u8 vertex_plain[] = {
    0x00,0x00,0x80,0xbf, 0x00,0x00,0x80,0x3f, 0x00,0x00,0x00,0x3f, 0x00,0x00,0x80,0x3f,
    0x00,0x00,0x00,0x3e, 0x00,0x00,0x00,0x3e, 0x00,0x00,0x00,0x00, 0x00,0x00,0x00,0x00,
    0x00,0x00,0x40,0x40, 0x00,0x00,0x80,0x3f, 0x00,0x00,0x00,0x3f, 0x00,0x00,0x80,0x3f,
    0x00,0x00,0x00,0x3e, 0x00,0x00,0x00,0x3e, 0x00,0x00,0x00,0x00, 0x00,0x00,0x00,0x00,
    0x00,0x00,0x80,0xbf, 0x00,0x00,0x40,0xc0, 0x00,0x00,0x00,0x3f, 0x00,0x00,0x80,0x3f,
    0x00,0x00,0x00,0x3e, 0x00,0x00,0x00,0x3e, 0x00,0x00,0x00,0x00, 0x00,0x00,0x00,0x00,
    0x00,0x00, 0x01,0x00, 0x02,0x00,
};

// The texture plaintext: mip zero texel (0, 0) green and distinct elsewhere,
// mip one and mip two distinct, exactly as the generator authors them.
static u8 expected_texture[84];

static void build_expected_texture(void) {
    u32 at = 0;
    expected_texture[at++] = 0; expected_texture[at++] = 255;
    expected_texture[at++] = 0; expected_texture[at++] = 255;
    for (u32 index = 1; index < 16; index++) {
        expected_texture[at++] = (u8)((index * 37) & 0xff);
        expected_texture[at++] = (u8)((index * 11) & 0xff);
        expected_texture[at++] = (u8)((index * 53) & 0xff);
        expected_texture[at++] = 255;
    }
    static const u8 chain[20] = {
        255,0,0,255, 0,0,255,255, 255,255,0,255, 0,255,255,255, 170,85,34,255,
    };
    for (u32 index = 0; index < 20; index++) {
        expected_texture[at++] = chain[index];
    }
    CHECK(at == 84);
}

// The guest backing of the vertex/index buffer: DirectStorage writes land
// here because the resource is guest-backed.
static u8 vertex_backing[128];
static u8 readback[256];
static const u16 vertex_path[] = {'C',':','\\','v','e','r','t','.','g','d',0};
static const u16 mip0_path[] = {'C',':','\\','m','i','p','0','.','g','d',0};
static const u16 chain_path[] = {'C',':','\\','c','h','a','i','n','.','g','d',0};
static const u16 corrupt_path[] = {'C',':','\\','c','o','r','r','u','p','t','.','g','d',0};

static void write_payload(const u16 *path, const u8 *bytes, u32 length) {
    u64 file = CreateFileW(path, GENERIC_READ_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
    CHECK(file != 0 && file != ~0ull);
    u32 written = 0;
    CHECK(WriteFile(file, bytes, length, &written, 0) != 0);
    CHECK(written == length);
    CHECK(CloseHandle(file) != 0);
}

static void make_file_request(struct Request *request, struct File *file, u64 offset,
                              u32 compressed, u64 destination_type, u32 uncompressed, u64 tag) {
    for (u32 index = 0; index < sizeof(*request); index++) {
        ((u8 *)request)[index] = 0;
    }
    request->options_compression = 1; // DSTORAGE_COMPRESSION_FORMAT_GDEFLATE
    request->options_types = destination_type << 1; // source file = 0
    request->source.file.source = file;
    request->source.file.offset = offset;
    request->source.file.size = compressed;
    request->uncompressed_size = uncompressed;
    request->cancellation_tag = tag;
}

static void expect_error(struct Queue *queue, u32 hresult) {
    struct QueueVtbl *vtbl = *(struct QueueVtbl **)queue;
    struct ErrorRecord record;
    for (u32 index = 0; index < sizeof(record); index++) {
        ((u8 *)&record)[index] = 0;
    }
    vtbl->RetrieveErrorRecord(queue, &record);
    CHECK(record.failure_count != 0);
    CHECK((u32)record.hresult == hresult);
    // A second retrieval reports no further failure.
    vtbl->RetrieveErrorRecord(queue, &record);
    CHECK(record.failure_count == 0);
}

struct TargetBinding { u64 target; u32 load; u32 clear; };
STATIC_ASSERT(target_binding_size, sizeof(struct TargetBinding) == 16);

__declspec(align(256)) static const float mvp[64] = {[0]=1,[5]=1,[10]=1,[15]=1};

// Matches the two-color pipeline configuration shape of the MRT witness,
// one target, no depth state.
struct ColorState { u32 mask, enable, source_rgb, dest_rgb, rgb_op, source_a, dest_a, alpha_op; };
struct FaceState { u32 compare, fail, depth_fail, pass; };
struct PipelineConfig {
    u32 count, depth_compare, depth_write, stencil_enable, read_mask, write_mask, ccw, reserved;
    struct ColorState colors[4];
    struct FaceState front, back;
};
static const struct PipelineConfig pipeline_config = {
    .count=1, .depth_compare=8, .depth_write=0, .stencil_enable=0,
    .colors={{.mask=15}},
};

// The 64-byte texture descriptor consumed by XenoraCreateTexture2DFromDesc,
// laid out as the D3D12_RESOURCE_DESC the service validates plus the Xenora
// backing-address extension in the last eight bytes.
static void build_texture_desc(u8 *desc, u32 width, u32 height, u16 mips, u32 format) {
    for (u32 index = 0; index < 64; index++) {
        desc[index] = 0;
    }
    *(u32 *)(desc + 0) = 3; // D3D12_RESOURCE_DIMENSION_TEXTURE2D
    *(u64 *)(desc + 16) = width;
    *(u32 *)(desc + 24) = height;
    *(u16 *)(desc + 28) = 1; // depth or array size
    *(u16 *)(desc + 30) = mips;
    *(u32 *)(desc + 32) = format;
    *(u32 *)(desc + 36) = 1; // sample count
}

void entry(void) {
    build_expected_texture();
    // A corrupt stream: the valid mip0 payload with the magic complement broken.
    u8 corrupt[sizeof(mip0_gdeflate)];
    for (u32 index = 0; index < sizeof(mip0_gdeflate); index++) {
        corrupt[index] = mip0_gdeflate[index];
    }
    corrupt[1] ^= 0xff;

    write_payload(vertex_path, vertex_gdeflate, sizeof(vertex_gdeflate));
    write_payload(mip0_path, mip0_gdeflate, sizeof(mip0_gdeflate));
    write_payload(chain_path, mip_chain_gdeflate, sizeof(mip_chain_gdeflate));
    write_payload(corrupt_path, corrupt, sizeof(corrupt));

    struct Factory *factory = 0;
    CHECK((u32)DStorageGetFactory(&IID_FACTORY, (void **)&factory) == S_OK);
    struct FactoryVtbl *fvt = *(struct FactoryVtbl **)factory;

    struct Queue *queue = 0;
    struct QueueDesc queue_desc = {0, 0x80, 0, {0}, "gpu-stream", 0};
    CHECK((u32)fvt->CreateQueue(factory, &queue_desc, &IID_QUEUE1, (void **)&queue) == S_OK);
    struct QueueVtbl *qvt = *(struct QueueVtbl **)queue;

    struct File *vertex_file = 0;
    struct File *mip0_file = 0;
    struct File *chain_file = 0;
    struct File *corrupt_file = 0;
    CHECK((u32)fvt->OpenFile(factory, vertex_path, &IID_FILE, (void **)&vertex_file) == S_OK);
    CHECK((u32)fvt->OpenFile(factory, mip0_path, &IID_FILE, (void **)&mip0_file) == S_OK);
    CHECK((u32)fvt->OpenFile(factory, chain_path, &IID_FILE, (void **)&chain_file) == S_OK);
    CHECK((u32)fvt->OpenFile(factory, corrupt_path, &IID_FILE, (void **)&corrupt_file) == S_OK);

    struct Status *status = 0;
    CHECK((u32)fvt->CreateStatusArray(factory, 4, 0, &IID_STATUS, (void **)&status) == S_OK);
    struct StatusVtbl *svt = *(struct StatusVtbl **)status;
    u64 done = CreateEventW(0, 1, 0, 0);
    CHECK(done != 0);

    u64 device, graphics_queue, allocator, list, target, fence;
    CHECK(XenoraCreateDevice(&device) == 0);
    CHECK(XenoraCreateCommandQueue(device, 0, &graphics_queue) == 0);
    CHECK(XenoraCreateCommandAllocator(device, 0, &allocator) == 0);
    CHECK(XenoraCreateCommandList(device, allocator, 0, &list) == 0);
    CHECK(XenoraCreateRenderTarget(device, WIDTH, HEIGHT, &target) == 0);
    CHECK(XenoraCreateFence(device, 0, &fence) == 0);

    // The vertex/index buffer is guest-backed: XenoraCreateBuffer requires a
    // guest backing, so its DirectStorage writes land in guest memory.
    u64 vertex_buffer;
    CHECK(XenoraCreateBuffer(device, (u64)vertex_backing, sizeof(vertex_backing), &vertex_buffer) == 0);

    // The texture is host-backed (backing zero): truly GPU-private storage
    // that only the DirectStorage GPU destination path can fill.
    u8 texture_desc[64];
    build_texture_desc(texture_desc, 4, 4, 3, 28);
    u64 texture;
    CHECK(XenoraCreateTexture2DFromDesc(device, (u64)texture_desc, &texture) == 0);

    struct Request request;

    // Vertices and indices stream into the buffer resource at offset zero.
    make_file_request(&request, vertex_file, 0, sizeof(vertex_gdeflate), 1, sizeof(vertex_plain), 0x11);
    request.destination.buffer.resource = vertex_buffer;
    request.destination.buffer.offset = 0;
    request.destination.buffer.size = sizeof(vertex_plain);
    qvt->EnqueueRequest(queue, &request);

    // Mip zero streams into the full-extent region of subresource zero.
    make_file_request(&request, mip0_file, 0, sizeof(mip0_gdeflate), 2, 64, 0x12);
    request.destination.texture_region.resource = texture;
    request.destination.texture_region.subresource = 0;
    request.destination.texture_region.left = 0;
    request.destination.texture_region.top = 0;
    request.destination.texture_region.front = 0;
    request.destination.texture_region.right = 4;
    request.destination.texture_region.bottom = 4;
    request.destination.texture_region.back = 1;
    qvt->EnqueueRequest(queue, &request);

    // Mips one and two stream through one multiple-subresources request.
    make_file_request(&request, chain_file, 0, sizeof(mip_chain_gdeflate), 3, 20, 0x13);
    request.destination.multiple.resource = texture;
    request.destination.multiple.first_subresource = 1;
    qvt->EnqueueRequest(queue, &request);

    qvt->EnqueueStatus(queue, status, 0);
    qvt->EnqueueSignal(queue, (void *)fence, 1);
    qvt->EnqueueSetEvent(queue, done);
    qvt->Submit(queue);

    // The event and the status entry complete behind the three requests, and
    // the fence is signaled in the same FIFO position.
    CHECK(WaitForSingleObject(done, 1000) == WAIT_OBJECT_0);
    CHECK(svt->IsComplete(status, 0) == 1);
    CHECK((u32)svt->GetHResult(status, 0) == S_OK);
    // Native GPU fences complete asynchronously, so the completed value is
    // polled with a bounded spin; the software reference answers at once.
    u64 completed = 0;
    for (u32 spin = 0; spin < 1000000 && completed < 1; spin++) {
        CHECK(XenoraGetFenceCompletedValue(fence, &completed) == 0);
    }
    CHECK(completed >= 1);

    // The vertex payload landed byte-exactly in the guest backing.
    for (u32 index = 0; index < sizeof(vertex_plain); index++) {
        CHECK(vertex_backing[index] == vertex_plain[index]);
    }

    // The texture backing holds the exact mip chain bytes.
    CHECK(XenoraReadbackResource(texture, (u64)readback, 84) == 0);
    for (u32 index = 0; index < 84; index++) {
        CHECK(readback[index] == expected_texture[index]);
    }

    // One translated indexed draw consumes the streamed buffer and texture.
    u64 srv_heap, sampler_heap, root, pipeline;
    CHECK(XenoraCreateDescriptorHeap(device, 0, 1, &srv_heap) == 0);
    CHECK(XenoraCreateDescriptorHeap(device, 1, 1, &sampler_heap) == 0);
    CHECK(XenoraCreateShaderResourceView(device, srv_heap, 0, texture, 28) == 0);
    CHECK(XenoraCreateSampler(device, sampler_heap, 0, 0, 1, 1, 1) == 0);
    CHECK(XenoraCreateRootSignature(device, 0, 1, &root) == 0);
    CHECK(XenoraCreateTranslatedPipelineState(device, root, (u64)mvp_vs, sizeof(mvp_vs),
                                              (u64)sample_ps, sizeof(sample_ps),
                                              (u64)&pipeline_config, &pipeline) == 0);
    CHECK(XenoraSetDescriptorHeaps(list, srv_heap, sampler_heap) == 0);
    CHECK(XenoraSetGraphicsRootSignature(list, root) == 0);
    CHECK(XenoraSetGraphicsRootDescriptorTable(list, 0, srv_heap, 0) == 0);
    CHECK(XenoraSetGraphicsRootDescriptorTable(list, 1, sampler_heap, 0) == 0);
    CHECK(XenoraSetViewport(list, WIDTH, HEIGHT) == 0);
    CHECK(XenoraSetVertexBuffer(list, 0, vertex_buffer, 0, 32) == 0);
    CHECK(XenoraSetIndexBuffer(list, vertex_buffer, 96, 57) == 0);
    struct TargetBinding binding[] = {{target, 1, RGBA(0, 0, 0, 255)}};
    CHECK(XenoraSetTranslatedRenderTargets(list, (u64)binding, 1) == 0);
    CHECK(XenoraSetPipelineState(list, pipeline) == 0);
    CHECK(XenoraSetTranslatedConstantBuffer(list, 0, 0, (u64)mvp, 256) == 0);
    CHECK(XenoraDrawIndexed(list, 3, 1, 0) == 0);
    CHECK(XenoraCloseCommandList(list) == 0);
    CHECK(XenoraExecuteCommandLists(graphics_queue, list) == 0);

    // Every pixel of the 4x3 target samples texel (0, 0): uniform green.
    CHECK(XenoraReadbackResource(target, (u64)readback, PIXELS * 4) == 0);
    for (u32 pixel = 0; pixel < PIXELS; pixel++) {
        u32 value = *(u32 *)(readback + pixel * 4);
        CHECK(value == RGBA(0, 255, 0, 255));
    }

    // Negative case: a corrupt GDeflate stream fails the request and the
    // status entry carries the decompression error.
    make_file_request(&request, corrupt_file, 0, sizeof(corrupt), 2, 64, 0x21);
    request.destination.texture_region.resource = texture;
    request.destination.texture_region.subresource = 0;
    request.destination.texture_region.left = 0;
    request.destination.texture_region.top = 0;
    request.destination.texture_region.front = 0;
    request.destination.texture_region.right = 4;
    request.destination.texture_region.bottom = 4;
    request.destination.texture_region.back = 1;
    qvt->EnqueueRequest(queue, &request);
    qvt->EnqueueStatus(queue, status, 1);
    qvt->Submit(queue);
    CHECK(svt->IsComplete(status, 1) == 1);
    CHECK((u32)svt->GetHResult(status, 1) == E_DSTORAGE_DECOMPRESSION_ERROR);
    expect_error(queue, E_DSTORAGE_DECOMPRESSION_ERROR);

    // Negative case: a buffer destination whose offset and size overflow the
    // buffer extent is refused at enqueue.
    make_file_request(&request, vertex_file, 0, sizeof(vertex_gdeflate), 1, sizeof(vertex_plain), 0x22);
    request.destination.buffer.resource = vertex_buffer;
    request.destination.buffer.offset = 64;
    request.destination.buffer.size = sizeof(vertex_plain);
    qvt->EnqueueRequest(queue, &request);
    expect_error(queue, E_INVALIDARG);

    // Negative case: a texture region outside the mip extent is refused.
    make_file_request(&request, mip0_file, 0, sizeof(mip0_gdeflate), 2, 64, 0x23);
    request.destination.texture_region.resource = texture;
    request.destination.texture_region.subresource = 0;
    request.destination.texture_region.left = 0;
    request.destination.texture_region.top = 0;
    request.destination.texture_region.front = 0;
    request.destination.texture_region.right = 5;
    request.destination.texture_region.bottom = 4;
    request.destination.texture_region.back = 1;
    qvt->EnqueueRequest(queue, &request);
    expect_error(queue, E_INVALIDARG);

    // Negative case: a subresource outside the mip chain is refused.
    make_file_request(&request, chain_file, 0, sizeof(mip_chain_gdeflate), 3, 20, 0x24);
    request.destination.multiple.resource = texture;
    request.destination.multiple.first_subresource = 3;
    qvt->EnqueueRequest(queue, &request);
    expect_error(queue, E_INVALIDARG);

    // Negative case: a BC1 region not aligned to whole 4x4 blocks is refused.
    u8 bc1_desc[64];
    build_texture_desc(bc1_desc, 8, 8, 1, 71);
    u64 bc1_texture;
    CHECK(XenoraCreateTexture2DFromDesc(device, (u64)bc1_desc, &bc1_texture) == 0);
    make_file_request(&request, mip0_file, 0, sizeof(mip0_gdeflate), 2, 64, 0x25);
    request.destination.texture_region.resource = bc1_texture;
    request.destination.texture_region.subresource = 0;
    request.destination.texture_region.left = 1;
    request.destination.texture_region.top = 0;
    request.destination.texture_region.front = 0;
    request.destination.texture_region.right = 5;
    request.destination.texture_region.bottom = 4;
    request.destination.texture_region.back = 1;
    qvt->EnqueueRequest(queue, &request);
    expect_error(queue, E_INVALIDARG);

    // Negative case: a destroyed resource handle is refused at enqueue.
    CHECK(XenoraDestroyResource(bc1_texture) == 0);
    make_file_request(&request, mip0_file, 0, sizeof(mip0_gdeflate), 2, 64, 0x26);
    request.destination.texture_region.resource = bc1_texture;
    request.destination.texture_region.subresource = 0;
    request.destination.texture_region.left = 0;
    request.destination.texture_region.top = 0;
    request.destination.texture_region.front = 0;
    request.destination.texture_region.right = 4;
    request.destination.texture_region.bottom = 4;
    request.destination.texture_region.back = 1;
    qvt->EnqueueRequest(queue, &request);
    expect_error(queue, E_INVALIDARG);

    // Negative case: a signal on an invalid fence handle is recorded.
    qvt->EnqueueSignal(queue, (void *)0xdeadbeef, 9);
    expect_error(queue, E_INVALIDARG);

    // The successful path stays intact after the negative cases: the fence
    // timeline still reads exactly the signaled value and the texture bytes
    // are unchanged.
    completed = 0;
    CHECK(XenoraGetFenceCompletedValue(fence, &completed) == 0);
    CHECK(completed == 1);
    CHECK(XenoraReadbackResource(texture, (u64)readback, 84) == 0);
    for (u32 index = 0; index < 84; index++) {
        CHECK(readback[index] == expected_texture[index]);
    }

    CHECK(XenoraDestroyResource(texture) == 0);
    CHECK(XenoraDestroyResource(vertex_buffer) == 0);
    CHECK(XenoraDestroyResource(target) == 0);
    CHECK(XenoraDestroyFence(fence) == 0);
    CloseHandle(done);
    ExitProcess(0);
}

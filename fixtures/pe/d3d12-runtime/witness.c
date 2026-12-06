// SPDX-License-Identifier: GPL-3.0-or-later
// Original freestanding Win64 guest exercising the desktop d3d12.dll
// runtime: device, command objects, barriers, compute dispatch through
// DXBC, fence/event synchronization and negative diagnostics. Output
// expectations derive from the fixture arithmetic in generate.py and the
// compute shader semantics, independently of the runtime.
#include "shaders.h"

int _fltused = 0;
typedef unsigned int u32;
typedef unsigned short u16;
typedef unsigned char u8;
typedef unsigned long long u64;
typedef u64 (*Method)(u64, ...);
typedef struct { Method *vtable; } Obj;
#define CALL(obj, slot, ...) ((obj)->vtable[slot]((u64)(obj), __VA_ARGS__))
#define CHECK(cond) do { if (!(cond)) ExitProcess(__LINE__); } while (0)
#define HR(call) ((u32)(call))
#define OK(call) CHECK(HR(call) == 0)
#define IMPORT __declspec(dllimport)
#define E_INVALIDARG 0x80070057u
#define E_POINTER 0x80004003u
#define E_FAIL 0x80004005u

IMPORT void ExitProcess(u32);
IMPORT u64 CreateEventW(u64, u32, u32, u64);
IMPORT u32 WaitForSingleObject(u64, u32);
IMPORT void CloseHandle(u64);
IMPORT u32 D3D12CreateDevice(u64, u32, const void *, Obj **);
IMPORT u32 D3D12GetDebugInterface(const void *, Obj **);

struct Guid { u32 a; u16 b, c; u8 d[8]; };
static const struct Guid iid_debug = {0x34444535, 0x8297, 0x4f47, {0xba, 0x63, 0xc5, 0x8a, 0xa5, 0xb1, 0x32, 0x3a}};
static const struct Guid iid_device = {0x18989830, 0x1b82, 0x4ae9, {0xb5, 0x6e, 0x0e, 0x43, 0x40, 0x38, 0xe2, 0x0c}};
static const struct Guid iid_queue = {0x0ece3e5c, 0x7a3c, 0x4251, {0x8e, 0x22, 0x72, 0xa5, 0xbe, 0x04, 0xf8, 0x12}};
static const struct Guid iid_allocator = {0x61026402, 0x9062, 0x4038, {0xa5, 0x7b, 0x45, 0xee, 0x1a, 0x57, 0x96, 0xa9}};
static const struct Guid iid_list = {0x5b276e6a, 0xbd86, 0x4d19, {0xbf, 0x52, 0xb5, 0xe5, 0x44, 0x98, 0x7f, 0x29}};
static const struct Guid iid_fence = {0xa4685904, 0xfecd, 0x4094, {0x8e, 0xc5, 0x73, 0xf5, 0x60, 0x37, 0xfb, 0x5e}};
static const struct Guid iid_root = {0xc554917a, 0x539a, 0x4ef0, {0x83, 0x38, 0x84, 0xdb, 0xd7, 0x35, 0x44, 0x22}};
static const struct Guid iid_pso = {0x765ac71f, 0xb0e9, 0x4953, {0xa8, 0x80, 0x4b, 0xb4, 0x24, 0x22, 0x36, 0x99}};
static const struct Guid iid_resource = {0x696423cd, 0x7c4c, 0x4ec1, {0x8c, 0x53, 0xbe, 0xeb, 0x01, 0x48, 0x59, 0x20}};

// Public structure layouts of d3d12.h.
struct HeapProps { u32 type, cpupage, mempools, visible; u64 creation_node, node_mask; };
struct ResourceDesc {
    u32 dimension; u32 alignment_lo; u64 width; u32 height;
    u16 depth, mips; u32 format; u32 sample_count, sample_quality;
    u32 layout; u32 flags; u32 pad;
};
struct QueueDesc { u32 type; int priority; u32 flags, node_mask; };
struct ComputePso {
    Obj *root;
    const void *shader;
    u64 shader_len;
    u64 node_mask, cached_ptr, cached_len, flags;
};
struct Barrier {
    u32 kind, flags;
    Obj *resource;
    u32 subresource, before, after, pad;
};

static void *memset(void *d, int c, u64 n) {
    u8 *p = d;
    while (n--) *p++ = (u8)c;
    return d;
}

int entry(void) {
    // Debug layer first, then the device at feature level 12_0.
    Obj *debug = 0;
    OK(D3D12GetDebugInterface(&iid_debug, &debug));
    CHECK(debug != 0);
    CALL(debug, 3, 0ULL); // EnableDebugLayer
    Obj *dev = 0;
    OK(D3D12CreateDevice(0, 0xc000u, &iid_device, &dev));
    CHECK(dev != 0);

    // Command infrastructure.
    struct QueueDesc qdesc = {0, 0, 0, 0};
    Obj *queue = 0;
    OK(CALL(dev, 8, &qdesc, &iid_queue, &queue)); // CreateCommandQueue
    CHECK(queue != 0);
    Obj *alloc = 0;
    OK(CALL(dev, 9, 0ULL, &iid_allocator, &alloc)); // CreateCommandAllocator
    Obj *fence = 0;
    OK(CALL(dev, 36, 0ULL, &iid_fence, &fence)); // CreateFence
    Obj *root = 0;
    OK(CALL(dev, 16, 0ULL, rts0_blob, (u64)sizeof(rts0_blob), &iid_root, &root)); // CreateRootSignature
    CHECK(root != 0);

    // Compute pipeline; a damaged blob must be rejected first.
    static u8 damaged[sizeof(compute_dxbc)];
    for (u32 i = 0; i < sizeof(compute_dxbc); ++i) damaged[i] = compute_dxbc[i];
    damaged[3] ^= 0xff;
    struct ComputePso bad_desc;
    memset(&bad_desc, 0, sizeof(bad_desc));
    bad_desc.root = root;
    bad_desc.shader = damaged;
    bad_desc.shader_len = sizeof(damaged);
    Obj *reject = 0;
    CHECK(HR(CALL(dev, 11, &bad_desc, &iid_pso, &reject)) != 0 && reject == 0);
    struct ComputePso pso_desc;
    memset(&pso_desc, 0, sizeof(pso_desc));
    pso_desc.root = root;
    pso_desc.shader = compute_dxbc;
    pso_desc.shader_len = sizeof(compute_dxbc);
    Obj *pso = 0;
    OK(CALL(dev, 11, &pso_desc, &iid_pso, &pso));
    CHECK(pso != 0);

    // Resources: upload input, DEFAULT unordered-access target, readback.
    struct HeapProps upload_heap = {2, 0, 0, 0, 0, 0};
    struct HeapProps default_heap = {1, 0, 0, 0, 0, 0};
    struct HeapProps readback_heap = {3, 0, 0, 0, 0, 0};
    struct ResourceDesc buf;
    memset(&buf, 0, sizeof(buf));
    buf.dimension = 0; // buffer
    buf.width = 256;
    buf.height = 1;
    buf.depth = 1;
    buf.mips = 1;
    buf.format = 0;
    buf.sample_count = 1;
    buf.layout = 1; // row major
    Obj *upload = 0, *target = 0, *readback = 0;
    OK(CALL(dev, 27, &upload_heap, 0ULL, &buf, 0x40ULL, 0ULL, &iid_resource, &upload));
    OK(CALL(dev, 27, &default_heap, 0ULL, &buf, 0ULL, 0ULL, &iid_resource, &target));
    OK(CALL(dev, 27, &readback_heap, 0ULL, &buf, 0x400ULL, 0ULL, &iid_resource, &readback));
    CHECK(upload && target && readback);

    // Shader-visible CBV_SRV_UAV descriptor heap with one slot, and a UAV
    // view of the target written into it. The GPU handle of slot zero is
    // the heap start itself.
    static const struct Guid iid_heap = {0x8e2f811b, 0x4527, 0x4247, {0x9e, 0x76, 0x3d, 0x4c, 0x8b, 0xbd, 0x1e, 0x8b}};
    struct HeapDesc { u32 type, count, flags, node_mask; } hdesc = {0, 1, 1, 0};
    Obj *heap = 0;
    OK(CALL(dev, 14, &hdesc, &iid_heap, &heap)); // CreateDescriptorHeap
    CHECK(heap != 0);
    u64 gpu_start = CALL(heap, 10, 0ULL); // GetGPUDescriptorHandleForHeapStart
    u64 cpu_start = CALL(heap, 9, 0ULL); // GetCPUDescriptorHandleForHeapStart
    CHECK(gpu_start != 0 && cpu_start == gpu_start);
    CALL(dev, 19, (u64)target, 0ULL, 0ULL, cpu_start); // CreateUnorderedAccessView

    // Negative: mapping a DEFAULT heap resource fails.
    void *badmap = 0;
    CHECK(HR(CALL(target, 8, 0ULL, 0ULL, &badmap)) != 0);

    // Upload input words 10, 20, 30, 40 through the upload heap map.
    u32 *host = 0;
    OK(CALL(upload, 8, 0ULL, 0ULL, &host));
    CHECK(host != 0);
    host[0] = 10; host[1] = 20; host[2] = 30; host[3] = 40;
    CALL(upload, 9, 0ULL, 0ULL); // Unmap

    // Command list: barrier target COMMON->UNORDERED_ACCESS, dispatch,
    // barrier ->COPY_SOURCE, copy into the readback heap.
    Obj *list = 0;
    OK(CALL(dev, 12, 0ULL, 0ULL, alloc, 0ULL, &iid_list, &list));
    CHECK(list != 0);
    // Negative: allocator reset while the list records must fail.
    CHECK(HR(CALL(alloc, 8, 0ULL)) == E_FAIL);
    CALL(list, 25, (u64)pso); // SetPipelineState
    CALL(list, 29, (u64)root); // SetComputeRootSignature
    struct Barrier barrier = {0, 0, target, 0, 0, 8, 0}; // transition to UAV
    CALL(list, 26, 1ULL, &barrier); // ResourceBarrier
    u32 constants[4] = {5, 0, 0, 0};
    CALL(list, 35, 0ULL, 4ULL, constants, 0ULL); // SetComputeRoot32BitConstants
    u64 srv_va = CALL(upload, 11, 0ULL); // GetGPUVirtualAddress
    u64 uav_va = CALL(target, 11, 0ULL);
    CHECK(srv_va != 0 && uav_va != 0 && srv_va != uav_va);
    (void)uav_va;
    CALL(list, 39, 1ULL, srv_va); // SetComputeRootShaderResourceView
    Obj *heaps[1] = {heap};
    CALL(list, 28, 1ULL, heaps); // SetDescriptorHeaps
    CALL(list, 31, 2ULL, gpu_start); // SetComputeRootDescriptorTable
    CALL(list, 14, 1ULL, 1ULL, 1ULL); // Dispatch(1,1,1)
    struct Barrier drain = {0, 0, target, 0, 8, 0x200, 0}; // UAV -> COPY_SOURCE
    CALL(list, 26, 1ULL, &drain);
    CALL(list, 15, (u64)readback, 0ULL, (u64)target, 0ULL, 16ULL); // CopyBufferRegion
    // Negative: executing an open list must fail.
    Obj *lists_open[1] = {list};
    CHECK(HR(CALL(queue, 10, 1ULL, lists_open)) == E_FAIL);
    OK(CALL(list, 9, 0ULL)); // Close

    // Execute, signal the fence, and wait through a real guest event.
    Obj *lists[1] = {list};
    OK(CALL(queue, 10, 1ULL, lists)); // ExecuteCommandLists
    OK(CALL(queue, 14, (u64)fence, 1ULL)); // queue Signal
    u64 event = CreateEventW(0, 0, 0, 0);
    CHECK(event != 0);
    OK(CALL(fence, 9, 1ULL, event)); // SetEventOnCompletion
    CHECK(WaitForSingleObject(event, 5000) == 0);
    CHECK(CALL(fence, 8, 0ULL) >= 1); // GetCompletedValue
    CloseHandle(event);

    // Verify: base_i = in_i + 5 + 2 + (odd?2:0), total = sum(base),
    // out_i = base_i + total. Inputs 10,20,30,40, constant 5.
    // base = {17,29,37,49}, total = 132, out = {149,161,169,181}.
    u32 expect[4] = {149, 161, 169, 181};
    u32 *result = 0;
    OK(CALL(readback, 8, 0ULL, 0ULL, &result));
    CHECK(result != 0);
    for (u32 i = 0; i < 4; ++i) CHECK(result[i] == expect[i]);
    CALL(readback, 9, 0ULL, 0ULL);

    ExitProcess(66);
    return 66;
}

void entrypoint(void) { entry(); }

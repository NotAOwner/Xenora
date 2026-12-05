// SPDX-License-Identifier: GPL-3.0-or-later
//
// Original freestanding PE32+ guest. The gfx1030 kernel is assembled from
// fixtures/rdna2/guest-compute-dispatch.s and embedded at build time.
typedef unsigned char u8;
typedef unsigned int u32;
typedef unsigned long long u64;

#include "guest-compute-shaders.h"

#define IMPORT __declspec(dllimport)
#define S_OK 0u
#define E_INVALIDARG 0x80070057u
#define COMPUTE 2u
#define CBV 1u
#define SRV 0x40u
#define UAV 8u
#define GROUP_WIDTH 64u
#define GROUPS 8u
#define LANES (GROUP_WIDTH * GROUPS)

struct ShaderDesc { const u8 *code; u32 byte_len, group_width; };
struct BufferView { u64 offset, byte_len; };

IMPORT void __declspec(noreturn) ExitProcess(u32 status);
IMPORT u32 XenoraCreateDevice(u64 *out);
IMPORT u32 XenoraCreateCommandQueue(u64 device, u32 type, u64 *out);
IMPORT u32 XenoraCreateCommandAllocator(u64 device, u32 type, u64 *out);
IMPORT u32 XenoraCreateCommandList(u64 device, u64 allocator, u32 type, u64 *out);
IMPORT u32 XenoraCloseCommandList(u64 list);
IMPORT u32 XenoraExecuteCommandLists(u64 queue, u64 list);
IMPORT u32 XenoraCreateFence(u64 device, u64 initial, u64 *out);
IMPORT u32 XenoraQueueSignal(u64 queue, u64 fence, u64 value);
IMPORT u32 XenoraGetFenceCompletedValue(u64 fence, u64 *out);
IMPORT u32 XenoraFrameWaitFence(u64 fence, u64 value, u32 timeout_ms);
IMPORT u32 XenoraDestroyFence(u64 fence);
IMPORT u32 XenoraCreateDescriptorHeap(u64 device, u32 type, u32 count, u64 *out);
IMPORT u32 XenoraSetDescriptorHeaps(u64 list, u64 resources, u64 samplers);
IMPORT u32 XenoraDestroyDescriptorHeap(u64 heap);
IMPORT u32 XenoraCreateComputeRootSignature(u64 device, u64 *out);
IMPORT u32 XenoraCreateComputePipelineState(u64 device, u64 root, const struct ShaderDesc *desc, u64 *out);
IMPORT u32 XenoraCreateComputeBuffer(u64 device, const void *initial, u64 bytes, u32 state, u64 *out);
IMPORT u32 XenoraCreateConstantBufferViewFromDesc(u64 device, u64 heap, u32 slot, u64 resource, const struct BufferView *desc);
IMPORT u32 XenoraCreateBufferShaderResourceViewFromDesc(u64 device, u64 heap, u32 slot, u64 resource, const struct BufferView *desc);
IMPORT u32 XenoraCreateUnorderedAccessViewFromDesc(u64 device, u64 heap, u32 slot, u64 resource, const struct BufferView *desc);
IMPORT u32 XenoraSetComputeRootSignature(u64 list, u64 root);
IMPORT u32 XenoraSetComputePipelineState(u64 list, u64 pipeline);
IMPORT u32 XenoraSetComputeRootDescriptorTable(u64 list, u32 parameter, u64 heap, u32 slot);
IMPORT u32 XenoraDispatch(u64 list, u32 x, u32 y, u32 z);
IMPORT u32 XenoraReadbackResource(u64 resource, void *out, u64 bytes);
IMPORT u32 XenoraCreateRenderTarget(u64 device, u32 width, u32 height, u64 *out);
IMPORT u32 XenoraDestroyResource(u64 resource);
IMPORT u32 XenoraDestroyComputePipelineState(u64 pipeline);
IMPORT u32 XenoraDestroyComputeRootSignature(u64 root);
IMPORT u32 XenoraDestroyCommandList(u64 list);
IMPORT u32 XenoraDestroyCommandAllocator(u64 allocator);
IMPORT u32 XenoraDestroyCommandQueue(u64 queue);
IMPORT u32 XenoraDestroyDevice(u64 device);

static u32 inputs[4][LANES];
static u32 group_seed[GROUPS];
static const u32 global_seed = 123456;
static const u32 loop_count = 3;
static u64 device, queue, allocator, list, fault_list, fence, heap, root, pipeline;
static u64 constant, srvs[4], uavs[4], dead, texture, sentinel;
static u64 completed_fence;
static u32 scratch[LANES];

struct Report {
    u32 magic, completed, group_width, groups;
    u32 reductions[LANES];
    u32 group_atomics[GROUPS];
    u32 loop_values[LANES];
    u32 global_atomic;
};
#pragma section(".compute", read, write)
__declspec(allocate(".compute")) static struct Report report;

static void require(u32 returned, u32 expected, u32 failure) {
    if (returned != expected) ExitProcess(failure);
}

static void refuse(u32 returned, u32 failure) {
    if (returned == S_OK) ExitProcess(failure);
}

static void bindings(u64 command_list) {
    require(XenoraSetDescriptorHeaps(command_list, heap, 0), S_OK, 30);
    require(XenoraSetComputeRootSignature(command_list, root), S_OK, 31);
    require(XenoraSetComputePipelineState(command_list, pipeline), S_OK, 32);
    require(XenoraSetComputeRootDescriptorTable(command_list, 0, heap, 0), S_OK, 33);
}

void entry(void) {
    const struct BufferView word = {0, 4}, lanes = {0, LANES * 4}, groups = {0, GROUPS * 4};
    const struct ShaderDesc shader = {shader_code, sizeof(shader_code), GROUP_WIDTH};
    const struct ShaderDesc graphics = {graphics_code, sizeof(graphics_code), GROUP_WIDTH};
    struct ShaderDesc bad_shader = shader;
    struct BufferView bad_view = {2, LANES * 4};

    report.magic = 0x43505531;
    report.group_width = GROUP_WIDTH;
    report.groups = GROUPS;

    require(XenoraCreateDevice(&device), S_OK, 1);
    require(XenoraCreateCommandQueue(device, COMPUTE, &queue), S_OK, 2);
    require(XenoraCreateCommandAllocator(device, COMPUTE, &allocator), S_OK, 3);
    require(XenoraCreateCommandList(device, allocator, COMPUTE, &list), S_OK, 4);
    require(XenoraCreateFence(device, 0, &fence), S_OK, 5);
    require(XenoraCreateDescriptorHeap(device, 0, 9, &heap), S_OK, 6);
    require(XenoraCreateComputeRootSignature(device, &root), S_OK, 7);

    sentinel = 0x12345678u;
    refuse(XenoraCreateComputePipelineState(device, root, &graphics, &sentinel), 8);
    bad_shader.group_width = 33;
    refuse(XenoraCreateComputePipelineState(device, root, &bad_shader, &sentinel), 9);
    if (sentinel != 0x12345678u) ExitProcess(10);
    require(XenoraCreateComputePipelineState(device, root, &shader, &pipeline), S_OK, 11);

    for (u32 i = 0; i < LANES; ++i) {
        inputs[0][i] = i + 1;
        inputs[1][i] = 2 * i + 3;
        inputs[2][i] = i ^ 0x55u;
        inputs[3][i] = 0xfffffff0u + (i & 7u);
    }
    for (u32 i = 0; i < GROUPS; ++i) group_seed[i] = 100 + i;
    require(XenoraCreateComputeBuffer(device, &loop_count, 4, CBV, &constant), S_OK, 12);
    require(XenoraCreateConstantBufferViewFromDesc(device, heap, 0, constant, &word), S_OK, 13);
    for (u32 i = 0; i < 4; ++i) {
        require(XenoraCreateComputeBuffer(device, inputs[i], LANES * 4, SRV, &srvs[i]), S_OK, 14);
        require(XenoraCreateBufferShaderResourceViewFromDesc(device, heap, i + 1, srvs[i], &lanes), S_OK, 15);
    }
    require(XenoraCreateComputeBuffer(device, 0, LANES * 4, UAV, &uavs[0]), S_OK, 16);
    require(XenoraCreateComputeBuffer(device, group_seed, GROUPS * 4, UAV, &uavs[1]), S_OK, 17);
    require(XenoraCreateComputeBuffer(device, 0, LANES * 4, UAV, &uavs[2]), S_OK, 18);
    require(XenoraCreateComputeBuffer(device, &global_seed, 4, UAV, &uavs[3]), S_OK, 19);

    // Alignment, bounds, wrong resource kind and retired resource refusals.
    require(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 5, uavs[0], &bad_view), E_INVALIDARG, 20);
    bad_view.offset = 0;
    bad_view.byte_len = LANES * 4 + 4;
    require(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 5, uavs[0], &bad_view), E_INVALIDARG, 21);
    require(XenoraCreateRenderTarget(device, 2, 2, &texture), S_OK, 22);
    require(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 5, texture, &word), E_INVALIDARG, 23);
    require(XenoraDestroyResource(texture), S_OK, 24);
    require(XenoraCreateComputeBuffer(device, 0, 4, UAV, &dead), S_OK, 25);
    require(XenoraDestroyResource(dead), S_OK, 26);
    refuse(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 5, dead, &word), 27);

    require(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 5, uavs[0], &lanes), S_OK, 28);
    require(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 6, uavs[1], &groups), S_OK, 29);
    require(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 7, uavs[2], &lanes), S_OK, 34);
    require(XenoraCreateUnorderedAccessViewFromDesc(device, heap, 8, uavs[3], &word), S_OK, 35);
    bindings(list);
    require(XenoraDispatch(list, 0, 2, 2), E_INVALIDARG, 36);
    require(XenoraDispatch(list, 65, 1, 1), E_INVALIDARG, 37);
    require(XenoraDispatch(list, 64, 64, 2), E_INVALIDARG, 38);

    // Two consecutive dispatches observe the previous UAV contents, while
    // each dispatch has fresh zeroed group-private LDS.
    require(XenoraDispatch(list, 2, 2, 2), S_OK, 39);
    require(XenoraDispatch(list, 2, 2, 2), S_OK, 40);
    require(XenoraCloseCommandList(list), S_OK, 41);
    require(XenoraExecuteCommandLists(queue, list), S_OK, 42);
    require(XenoraQueueSignal(queue, fence, 1), S_OK, 43);
    require(XenoraFrameWaitFence(fence, 1, 1000), S_OK, 71);
    require(XenoraGetFenceCompletedValue(fence, &completed_fence), S_OK, 44);
    if (completed_fence != 1) ExitProcess(45);

    require(XenoraReadbackResource(uavs[0], report.reductions, LANES * 4), S_OK, 46);
    require(XenoraReadbackResource(uavs[1], report.group_atomics, GROUPS * 4), S_OK, 47);
    require(XenoraReadbackResource(uavs[2], report.loop_values, LANES * 4), S_OK, 48);
    require(XenoraReadbackResource(uavs[3], &report.global_atomic, 4), S_OK, 49);

    // A valid descriptor may still be too short for a dynamic index. Refuse
    // execution (including partial UAV writes) on both CPU and Metal.
    require(XenoraDestroyCommandList(list), S_OK, 50);
    require(XenoraCreateBufferShaderResourceViewFromDesc(device, heap, 1, srvs[0], &word), S_OK, 51);
    require(XenoraCreateCommandList(device, allocator, COMPUTE, &fault_list), S_OK, 52);
    bindings(fault_list);
    require(XenoraDispatch(fault_list, 1, 1, 1), S_OK, 53);
    require(XenoraCloseCommandList(fault_list), S_OK, 54);
    refuse(XenoraExecuteCommandLists(queue, fault_list), 55);
    require(XenoraReadbackResource(uavs[0], scratch, LANES * 4), S_OK, 56);
    for (u32 i = 0; i < LANES; ++i) if (scratch[i] != report.reductions[i]) ExitProcess(57);
    require(XenoraReadbackResource(uavs[1], scratch, GROUPS * 4), S_OK, 58);
    for (u32 i = 0; i < GROUPS; ++i) if (scratch[i] != report.group_atomics[i]) ExitProcess(59);
    require(XenoraReadbackResource(uavs[2], scratch, LANES * 4), S_OK, 72);
    for (u32 i = 0; i < LANES; ++i) if (scratch[i] != report.loop_values[i]) ExitProcess(73);
    require(XenoraReadbackResource(uavs[3], scratch, 4), S_OK, 74);
    if (scratch[0] != report.global_atomic) ExitProcess(75);
    scratch[0] = 0x12345678u;
    require(XenoraReadbackResource(uavs[3], scratch, 8), E_INVALIDARG, 76);
    if (scratch[0] != 0x12345678u) ExitProcess(77);

    require(XenoraDestroyCommandList(fault_list), S_OK, 60);
    require(XenoraDestroyComputePipelineState(pipeline), S_OK, 61);
    require(XenoraDestroyComputeRootSignature(root), S_OK, 62);
    require(XenoraDestroyDescriptorHeap(heap), S_OK, 63);
    for (u32 i = 0; i < 4; ++i) {
        require(XenoraDestroyResource(srvs[i]), S_OK, 64);
        require(XenoraDestroyResource(uavs[i]), S_OK, 65);
    }
    require(XenoraDestroyResource(constant), S_OK, 66);
    require(XenoraDestroyFence(fence), S_OK, 67);
    require(XenoraDestroyCommandAllocator(allocator), S_OK, 68);
    require(XenoraDestroyCommandQueue(queue), S_OK, 69);
    require(XenoraDestroyDevice(device), S_OK, 70);
    report.completed = 2;
    ExitProcess(0);
}

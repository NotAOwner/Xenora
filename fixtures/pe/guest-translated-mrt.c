// SPDX-License-Identifier: GPL-3.0-or-later

// An original freestanding guest for the synthetic translated graphics ABI.
#include "translated-shaders.h"
typedef unsigned int u32;
typedef unsigned long long u64;
typedef unsigned short u16;
#define IMPORT __declspec(dllimport)
#define REQUIRE(condition) do { if (!(condition)) ExitProcess(__LINE__); } while (0)
#define E_INVALIDARG 0x80070057u
#define E_FAIL 0x80004005u
#define WIDTH 4u
#define HEIGHT 3u
#define PIXELS (WIDTH * HEIGHT)
#define FRAME_BYTES (PIXELS * 4u)
#define RGBA(r,g,b,a) ((u32)(r) | ((u32)(g) << 8) | ((u32)(b) << 16) | ((u32)(a) << 24))

IMPORT void __declspec(noreturn) ExitProcess(u32 code);
IMPORT u32 XenoraCreateDevice(u64 *out);
IMPORT u32 XenoraCreateCommandQueue(u64 device, u32 type, u64 *out);
IMPORT u32 XenoraCreateCommandAllocator(u64 device, u32 type, u64 *out);
IMPORT u32 XenoraCreateCommandList(u64 device, u64 allocator, u32 type, u64 *out);
IMPORT u32 XenoraCreateBuffer(u64 device, u64 address, u64 bytes, u64 *out);
IMPORT u32 XenoraCreateRenderTarget(u64 device, u32 width, u32 height, u64 *out);
IMPORT u32 XenoraCreateTranslatedDepthStencil(u64 device, u32 width, u32 height, u64 *out);
IMPORT u32 XenoraCreateTexture2D(u64 device, u32 width, u32 height, u32 format, u64 address, u64 *out);
IMPORT u32 XenoraCreateDescriptorHeap(u64 device, u32 type, u32 count, u64 *out);
IMPORT u32 XenoraCreateShaderResourceView(u64 device, u64 heap, u32 slot, u64 resource, u32 format);
IMPORT u32 XenoraCreateSampler(u64 device, u64 heap, u32 slot, u32 filter, u32 u, u32 v, u32 w);
IMPORT u32 XenoraCreateRootSignature(u64 device, u32 srv, u32 sampler, u64 *out);
IMPORT u32 XenoraCreateTranslatedPipelineState(u64 device, u64 root, u64 vs, u32 vs_len, u64 ps, u32 ps_len, u64 config, u64 *out);
IMPORT u32 XenoraSetDescriptorHeaps(u64 list, u64 srv, u64 sampler);
IMPORT u32 XenoraSetGraphicsRootSignature(u64 list, u64 root);
IMPORT u32 XenoraSetGraphicsRootDescriptorTable(u64 list, u32 parameter, u64 heap, u32 slot);
IMPORT u32 XenoraSetPipelineState(u64 list, u64 pipeline);
IMPORT u32 XenoraSetTranslatedRenderTargets(u64 list, u64 bindings, u32 count);
IMPORT u32 XenoraSetTranslatedDepthStencil(u64 list, u64 target, u32 flags, u32 clear_depth, u32 clear_stencil);
IMPORT u32 XenoraSetTranslatedStencilReference(u64 list, u32 reference);
IMPORT u32 XenoraSetTranslatedConstantBuffer(u64 list, u32 stage, u32 slot, u64 address, u32 bytes);
IMPORT u32 XenoraSetScissorRect(u64 list, u32 left, u32 top, u32 right, u32 bottom);
IMPORT u32 XenoraSetVertexBuffer(u64 list, u32 slot, u64 resource, u64 offset, u64 stride);
IMPORT u32 XenoraSetIndexBuffer(u64 list, u64 resource, u64 offset, u32 format);
IMPORT u32 XenoraSetViewport(u64 list, u32 width, u32 height);
IMPORT u32 XenoraDrawIndexed(u64 list, u32 count, u32 instances, u64 start);
IMPORT u32 XenoraCloseCommandList(u64 list);
IMPORT u32 XenoraExecuteCommandLists(u64 queue, u64 list);
IMPORT u32 XenoraReadbackResource(u64 target, u64 address, u64 bytes);
IMPORT u32 XenoraGetLastFrameInfo(u32 *info);

struct Vertex { float position[4], attribute[4]; };
static const struct Vertex vertices[] = {
    {{-1, 1, 0.75f, 1}, {0.5f, 0.5f, 0, 0}},
    {{ 0, 1, 0.75f, 1}, {0.5f, 0.5f, 0, 0}},
    {{-1,-1, 0.75f, 1}, {0.5f, 0.5f, 0, 0}},
    {{ 0,-1, 0.75f, 1}, {0.5f, 0.5f, 0, 0}},
    {{0.5625f, 1, 0.875f, 1}, {0,0,0,0}},
    {{4.5625f, 1, 0.875f, 1}, {0,0,0,0}},
    {{0.5625f,-3, 0.875f, 1}, {0,0,0,0}},
};
static const u16 indices[] = {0,1,2,1,3,2,4,5,6};
static const u32 texel = RGBA(0,0,255,255);
__declspec(align(256)) static const float mvp[64] = {[0]=1,[5]=1,[10]=1,[15]=1};
__declspec(align(256)) static const float mask[64] = {[4]=1,[7]=1};
// All four x offsets move the left boundary to -0.3125 (screen x=1.375).
// Dropping any one would move it right of the two tested pixel centers.
__declspec(align(256)) static const float vertex_cb[4][64] = {
    {[4]=-0.125f}, {[8]=-0.1875f}, {[12]=-0.25f}, {[16]=-0.3125f},
};
// The second pixel stage loads four independent colors, one from each slot.
__declspec(align(256)) static const float pixel_cb[4][64] = {
    {[0]=1,[3]=1.0f/3.0f}, {[6]=1,[7]=1}, {[8]=1}, {[12]=1,[13]=1,[14]=1,[15]=1},
};

struct ColorState { u32 mask, enable, source_rgb, dest_rgb, rgb_op, source_a, dest_a, alpha_op; };
struct FaceState { u32 compare, fail, depth_fail, pass; };
struct PipelineConfig {
    u32 count, depth_compare, depth_write, stencil_enable, read_mask, write_mask, ccw, reserved;
    struct ColorState colors[4];
    struct FaceState front, back;
};
_Static_assert(sizeof(struct PipelineConfig) == 192, "pipeline config ABI");
// Both faces replace the stencil on covered fragments in pass one.
static const struct PipelineConfig pass1 = {
    .count=2, .depth_compare=2, .depth_write=1, .stencil_enable=1, .read_mask=255, .write_mask=255,
    .colors={{.mask=15},{.mask=15}}, .front={8,1,1,3}, .back={8,1,1,3},
};
// The second pass tests equality, writes exported depth, and increments the
// stencil. The four targets use alpha blend, blue-only, additive, and opaque.
static const struct PipelineConfig pass2 = {
    .count=4, .depth_compare=2, .depth_write=1, .stencil_enable=1, .read_mask=255, .write_mask=255,
    .colors={{15,1,5,6,1,2,6,1},{.mask=4},{15,1,2,2,1,2,2,1},{.mask=15}},
    .front={3,1,1,7}, .back={3,1,1,7},
};
// The shader pair for pass one exports exactly two colors. A third enabled
// target, and color-named factors in the alpha equation, are invalid PSOs.
static const struct PipelineConfig wrong_count = {
    .count=3, .depth_compare=8,
    .colors={{.mask=15},{.mask=15},{.mask=15}},
};
static const struct PipelineConfig wrong_alpha = {
    .count=2, .depth_compare=8,
    .colors={{15,1,5,6,1,3,6,1},{.mask=15}},
};
// Even without depth/stencil testing or depth writes in the descriptor,
// a shader exporting MRTZ requires a depth attachment.
static const struct PipelineConfig mrtz_no_depth_state = {
    .count=4, .depth_compare=8,
    .colors={{.mask=15},{.mask=15},{.mask=15},{.mask=15}},
};
struct TargetBinding { u64 target; u32 load; u32 clear; };
_Static_assert(sizeof(struct TargetBinding) == 16, "target binding ABI");
struct Report {
    u32 frame[4];
    u32 colors[4][PIXELS];
    u32 depth[PIXELS];
    unsigned char stencil[PIXELS];
};
_Static_assert(sizeof(struct Report) == 268, "report ABI");
#pragma section(".mrt", read, write)
__declspec(allocate(".mrt")) static struct Report report;

void entry(void) {
    u64 device, queue, allocator, list, geometry, index, colors[4], depth, texture, srv, sampler, root, pipelines[4];
    REQUIRE(XenoraCreateDevice(&device) == 0);
    REQUIRE(XenoraCreateCommandQueue(device,0,&queue) == 0);
    REQUIRE(XenoraCreateCommandAllocator(device,0,&allocator) == 0);
    REQUIRE(XenoraCreateCommandList(device,allocator,0,&list) == 0);
    REQUIRE(XenoraCreateBuffer(device,(u64)vertices,sizeof(vertices),&geometry) == 0);
    REQUIRE(XenoraCreateBuffer(device,(u64)indices,sizeof(indices),&index) == 0);
    for (u32 i=0;i<4;++i) REQUIRE(XenoraCreateRenderTarget(device,WIDTH,HEIGHT,&colors[i]) == 0);
    REQUIRE(XenoraCreateTranslatedDepthStencil(device,WIDTH,HEIGHT,&depth) == 0);
    REQUIRE(XenoraCreateTexture2D(device,1,1,28,(u64)&texel,&texture) == 0);
    REQUIRE(XenoraCreateDescriptorHeap(device,0,1,&srv) == 0);
    REQUIRE(XenoraCreateDescriptorHeap(device,1,1,&sampler) == 0);
    REQUIRE(XenoraCreateShaderResourceView(device,srv,0,texture,28) == 0);
    REQUIRE(XenoraCreateSampler(device,sampler,0,0,1,1,1) == 0);
    REQUIRE(XenoraCreateRootSignature(device,0,1,&root) == 0);
    u64 rejected = 0x123456789abcdef0ULL;
    REQUIRE(XenoraCreateTranslatedPipelineState(device,root,(u64)mvp_vs,sizeof(mvp_vs),(u64)sample_ps,sizeof(sample_ps),(u64)&wrong_count,&rejected) == E_INVALIDARG);
    REQUIRE(rejected == 0x123456789abcdef0ULL);
    REQUIRE(XenoraCreateTranslatedPipelineState(device,root,(u64)mvp_vs,sizeof(mvp_vs),(u64)sample_ps,sizeof(sample_ps),(u64)&wrong_alpha,&rejected) == E_INVALIDARG);
    REQUIRE(rejected == 0x123456789abcdef0ULL);
    REQUIRE(XenoraCreateTranslatedPipelineState(device,root,(u64)mvp_vs,sizeof(mvp_vs),(u64)sample_ps,sizeof(sample_ps),(u64)&pass1,&pipelines[0]) == 0);
    REQUIRE(XenoraCreateTranslatedPipelineState(device,root,(u64)cbv_vs,sizeof(cbv_vs),(u64)mrt_ps,sizeof(mrt_ps),(u64)&pass2,&pipelines[1]) == 0);
    REQUIRE(XenoraCreateTranslatedPipelineState(device,root,(u64)cbv_vs,sizeof(cbv_vs),(u64)mrt_ps,sizeof(mrt_ps),(u64)&mrtz_no_depth_state,&pipelines[2]) == 0);
    REQUIRE(XenoraCreateTranslatedPipelineState(device,root,(u64)cbv_vs,sizeof(cbv_vs),(u64)long_cbv_ps,sizeof(long_cbv_ps),(u64)&pass2,&pipelines[3]) == 0);
    REQUIRE(XenoraSetDescriptorHeaps(list,srv,sampler) == 0);
    REQUIRE(XenoraSetGraphicsRootSignature(list,root) == 0);
    REQUIRE(XenoraSetGraphicsRootDescriptorTable(list,0,srv,0) == 0);
    REQUIRE(XenoraSetGraphicsRootDescriptorTable(list,1,sampler,0) == 0);
    REQUIRE(XenoraSetViewport(list,WIDTH,HEIGHT) == 0);
    REQUIRE(XenoraSetVertexBuffer(list,0,geometry,0,sizeof(struct Vertex)) == 0);
    REQUIRE(XenoraSetIndexBuffer(list,index,0,57) == 0);

    // Invalid record-time calls must fail without contaminating the list.
    struct TargetBinding duplicate[] = {{colors[0],0,0},{colors[0],0,0}};
    REQUIRE(XenoraSetTranslatedRenderTargets(list,(u64)duplicate,2) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedRenderTargets(list,(u64)duplicate,0) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedDepthStencil(list,colors[0],0,0,0) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedDepthStencil(list,depth,4,0,0) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedDepthStencil(list,depth,1,0x7fc00000,0) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedDepthStencil(list,depth,2,0,256) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedStencilReference(list,256) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedConstantBuffer(list,2,0,(u64)mvp,256) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedConstantBuffer(list,0,4,(u64)mvp,256) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedConstantBuffer(list,0,0,(u64)mvp+4,256) == E_INVALIDARG);
    REQUIRE(XenoraSetTranslatedConstantBuffer(list,0,0,(u64)mvp,128) == E_INVALIDARG);
    REQUIRE(XenoraSetScissorRect(list,3,0,1,2) == E_INVALIDARG);
    struct TargetBinding first[] = {{colors[0],1,RGBA(0,0,0,255)},{colors[1],1,RGBA(0,0,0,255)}};
    REQUIRE(XenoraSetTranslatedRenderTargets(list,(u64)first,2) == 0);
    REQUIRE(XenoraSetTranslatedDepthStencil(list,depth,3,0x3f800000,0) == 0);
    REQUIRE(XenoraSetPipelineState(list,pipelines[0]) == 0);
    REQUIRE(XenoraSetTranslatedStencilReference(list,3) == 0);
    REQUIRE(XenoraSetTranslatedConstantBuffer(list,0,0,(u64)mvp,256) == 0);
    REQUIRE(XenoraSetTranslatedConstantBuffer(list,1,1,(u64)mask,256) == 0);
    REQUIRE(XenoraDrawIndexed(list,6,1,0) == 0);

    struct TargetBinding second[] = {{colors[0],0,0},{colors[1],0,0},{colors[2],1,RGBA(0,255,0,255)},{colors[3],1,RGBA(0,0,0,255)}};
    REQUIRE(XenoraSetTranslatedRenderTargets(list,(u64)second,4) == 0);
    REQUIRE(XenoraSetTranslatedDepthStencil(list,depth,0,0,0) == 0);
    REQUIRE(XenoraSetPipelineState(list,pipelines[1]) == 0);
    REQUIRE(XenoraSetTranslatedStencilReference(list,3) == 0);
    REQUIRE(XenoraSetScissorRect(list,1,0,4,2) == 0);
    for (u32 i=0;i<4;++i) {
        REQUIRE(XenoraSetTranslatedConstantBuffer(list,0,i,(u64)vertex_cb[i],256) == 0);
        REQUIRE(XenoraSetTranslatedConstantBuffer(list,1,i,(u64)pixel_cb[i],256) == 0);
    }
    REQUIRE(XenoraDrawIndexed(list,3,1,6) == 0);
    REQUIRE(XenoraCloseCommandList(list) == 0);
    REQUIRE(XenoraExecuteCommandLists(queue,list) == 0);
    REQUIRE(XenoraGetLastFrameInfo(report.frame) == 0);
    REQUIRE(report.frame[0] <= 1 && report.frame[1]==WIDTH && report.frame[2]==HEIGHT && report.frame[3]==2);
    for (u32 i=0;i<4;++i) REQUIRE(XenoraReadbackResource(colors[i],(u64)report.colors[i],FRAME_BYTES) == 0);
    REQUIRE(XenoraReadbackResource(depth,(u64)report.depth,FRAME_BYTES+PIXELS) == 0);
    for (u32 y=0;y<HEIGHT;++y) {
        for (u32 x=0;x<WIDTH;++x) {
            u32 i=y*WIDTH+x;
            u32 left=x<2, overlay=x==1 && y<2;
            REQUIRE(report.colors[0][i] == (overlay?RGBA(85,0,170,255):left?RGBA(0,0,255,255):RGBA(0,0,0,255)));
            REQUIRE(report.colors[1][i] == (overlay?RGBA(255,0,255,255):left?RGBA(255,0,0,255):RGBA(0,0,0,255)));
            REQUIRE(report.colors[2][i] == (overlay?RGBA(255,255,0,255):RGBA(0,255,0,255)));
            REQUIRE(report.colors[3][i] == (overlay?RGBA(255,255,255,255):RGBA(0,0,0,255)));
            REQUIRE(report.depth[i] == (overlay?0x3f000000u:left?0x3f400000u:0x3f800000u));
            REQUIRE(report.stencil[i] == (overlay?4u:left?3u:0u));
        }
    }
    // Each rejected draw must leave the successful frame and its attachments
    // intact. Use a separate list so the failing condition is independent.
    enum InvalidDraw { MISSING_CBV, SHORT_CBV, COLOR_COUNT, MISSING_DEPTH, OUTSIDE_SCISSOR };
    for (u32 invalid=MISSING_CBV; invalid<=OUTSIDE_SCISSOR; ++invalid) {
        u64 bad_list;
        REQUIRE(XenoraCreateCommandList(device,allocator,0,&bad_list) == 0);
        REQUIRE(XenoraSetGraphicsRootSignature(bad_list,root) == 0);
        u32 pipeline=invalid==MISSING_DEPTH?2:invalid==SHORT_CBV?3:1;
        REQUIRE(XenoraSetPipelineState(bad_list,pipelines[pipeline]) == 0);
        REQUIRE(XenoraSetViewport(bad_list,WIDTH,HEIGHT) == 0);
        REQUIRE(XenoraSetVertexBuffer(bad_list,0,geometry,0,sizeof(struct Vertex)) == 0);
        REQUIRE(XenoraSetIndexBuffer(bad_list,index,0,57) == 0);
        REQUIRE(XenoraSetTranslatedRenderTargets(bad_list,(u64)second,invalid==COLOR_COUNT?3:4) == 0);
        if (invalid != MISSING_DEPTH) {
            REQUIRE(XenoraSetTranslatedDepthStencil(bad_list,depth,0,0,0) == 0);
            REQUIRE(XenoraSetTranslatedStencilReference(bad_list,3) == 0);
        }
        REQUIRE(XenoraSetScissorRect(bad_list,1,0,invalid==OUTSIDE_SCISSOR?WIDTH+1:WIDTH,2) == 0);
        for (u32 i=0;i<4;++i) {
            REQUIRE(XenoraSetTranslatedConstantBuffer(bad_list,0,i,(u64)vertex_cb[i],256) == 0);
            if (invalid != MISSING_CBV || i != 3) {
                REQUIRE(XenoraSetTranslatedConstantBuffer(bad_list,1,i,(u64)pixel_cb[i],256) == 0);
            }
        }
        REQUIRE(XenoraDrawIndexed(bad_list,3,1,6) == 0);
        REQUIRE(XenoraCloseCommandList(bad_list) == 0);
        REQUIRE(XenoraExecuteCommandLists(queue,bad_list) == (invalid==OUTSIDE_SCISSOR?E_INVALIDARG:E_FAIL));
        u32 frame[4];
        REQUIRE(XenoraGetLastFrameInfo(frame) == 0);
        for (u32 i=0;i<4;++i) REQUIRE(frame[i] == report.frame[i]);
        unsigned char bytes[FRAME_BYTES+PIXELS];
        for (u32 i=0;i<4;++i) {
            REQUIRE(XenoraReadbackResource(colors[i],(u64)bytes,FRAME_BYTES) == 0);
            for (u32 j=0;j<FRAME_BYTES;++j) REQUIRE(bytes[j] == ((unsigned char*)report.colors[i])[j]);
        }
        REQUIRE(XenoraReadbackResource(depth,(u64)bytes,sizeof(bytes)) == 0);
        for (u32 i=0;i<FRAME_BYTES;++i) REQUIRE(bytes[i] == ((unsigned char*)report.depth)[i]);
        for (u32 i=0;i<PIXELS;++i) REQUIRE(bytes[FRAME_BYTES+i] == report.stencil[i]);
    }
    ExitProcess(0);
}

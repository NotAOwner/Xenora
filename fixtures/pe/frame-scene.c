// SPDX-License-Identifier: GPL-3.0-or-later
//
// Original PE32+ guest rendering a small three-dimensional scene on the
// synthetic frame pipeline of xenora_graphics.dll (docs/runtime/guest-frame.md).
// No C library is linked.
//
// Each of three frames runs three passes in one command list:
//   1. a depth-only pass draws three indexed, instanced cubes into a 512 by 512
//      shadow map from a light looking straight down;
//   2. the main pass draws, into a 640 by 360 target with depth, a ground
//      plane that samples a mipmapped texture (explicit level per frame) and
//      the shadow map, then the cubes;
//   3. a composite pass samples that target into a 1280 by 720 target, which
//      is copied to a readback buffer.
// The camera matrices change every frame through constant buffer views, the
// cubes move through a per-instance stream, and the guest rewrites a quadrant
// of the ground texture through its mapped upload buffer. Frames are submitted
// asynchronously and one fence wait collects them.
//
// The program checks only that calls succeed and that refused calls fail. It
// leaves the readback buffers alive and records their addresses in the .frame
// section; crates/loader/tests/guest_frame_scene.rs verifies the pixels with
// its own ray caster and against the software reference.
//
// The camera tables come from a camera 7 units from the origin and 4 up,
// looking at (0, 0.25, 0), yawed 0, 20 and -25 degrees, with a vertical field
// of view of 50 degrees, aspect 16:9, near 0.5 and far 30, left handed.
//
// Build with fixtures/pe/build-frame-scene.sh.
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;

int _fltused = 0;

#define IMPORT __declspec(dllimport)
#define S_OK 0u
#define E_INVALIDARG 0x80070057u
#define E_ACCESSDENIED 0x80070005u

#define UPLOAD_HEAP 2u
#define DEFAULT_HEAP 1u
#define READBACK_HEAP 3u

#define STATE_COMMON 0u
#define STATE_VERTEX_AND_INDEX 0x3u
#define STATE_RENDER_TARGET 0x4u
#define STATE_DEPTH_WRITE 0x10u
#define STATE_PIXEL_RESOURCE 0x80u
#define STATE_COPY_DEST 0x400u
#define STATE_COPY_SOURCE 0x800u

#define RGBA8 28u
#define D32_FLOAT 40u
#define R32_FLOAT 41u
#define R16_UINT 57u

#define FRAMES 3u
#define SHADOW_SIZE 512u
#define SCENE_WIDTH 640u
#define SCENE_HEIGHT 360u
#define SCREEN_WIDTH 1280u
#define SCREEN_HEIGHT 720u
#define SCREEN_PITCH (SCREEN_WIDTH * 4u)
#define TEXTURE_SIZE 16u
#define TEXTURE_LEVELS 5u

// Offsets of the upload buffer.
#define FRAME_CONSTANTS(f) ((f) * 1024u)
#define COMPOSITE_MATRIX 3072u
#define WHITE_CONSTANTS 3328u
#define INSTANCES(f) (4096u + (f) * 128u)
#define GEOMETRY 8192u
#define TEXTURE_LEVEL_0 12288u
#define QUADRANT(f) (20480u + (f) * 2048u)
#define UPLOAD_BYTES 26624u

// Offsets inside the geometry buffer.
#define CUBE_VERTICES 0u
#define GROUND_VERTICES 768u
#define QUAD_VERTICES 960u
#define CUBE_INDICES 1152u
#define GEOMETRY_BYTES 1224u

// Descriptor slots: four constant buffers per frame, then the others.
#define LIGHT_MATRIX_VIEW(f) ((f) * 4u + 0u)
#define CAMERA_MATRIX_VIEW(f) ((f) * 4u + 1u)
#define GROUND_CONSTANTS_VIEW(f) ((f) * 4u + 2u)
#define CUBE_CONSTANTS_VIEW(f) ((f) * 4u + 3u)
#define COMPOSITE_MATRIX_VIEW 12u
#define WHITE_VIEW 13u
#define GROUND_TEXTURE_VIEW 14u
#define SHADOW_VIEW 15u
#define SCENE_VIEW 16u
#define VIEW_COUNT 17u

struct Footprint {
    u64 buffer;
    u64 offset;
    u32 row_pitch;
    u32 level;
    u64 texture;
};

IMPORT void __declspec(noreturn) ExitProcess(u32 status);
IMPORT u32 XenoraCreateDevice(u64 *device);
IMPORT u32 XenoraCreateCommandQueue(u64 device, u32 list_type, u64 *queue);
IMPORT u32 XenoraCreateFence(u64 device, u64 initial, u64 *fence);
IMPORT u32 XenoraGetFenceCompletedValue(u64 fence, u64 *value);
IMPORT u32 XenoraQueueSignal(u64 queue, u64 fence, u64 value);
IMPORT u32 XenoraDestroyFence(u64 fence);
IMPORT u32 XenoraDestroyCommandQueue(u64 queue);
IMPORT u32 XenoraDestroyDevice(u64 device);
IMPORT u32 XenoraFrameCreateBuffer(u64 device, u32 heap, u64 size, u64 *resource);
IMPORT u32 XenoraFrameCreateTexture2D(u64 device, const u32 *desc, u64 *resource);
IMPORT u32 XenoraFrameMap(u64 resource, u8 **data);
IMPORT u32 XenoraFrameDestroyResource(u64 resource);
IMPORT u32 XenoraFrameGetMemoryInfo(u64 *info);
IMPORT u32 XenoraFrameGetInfo(u64 *info);
IMPORT u32 XenoraFrameCreateDescriptorHeap(u64 device, u32 type, u32 count, u64 *heap);
IMPORT u32 XenoraFrameDestroyDescriptorHeap(u64 heap);
IMPORT u32 XenoraFrameCreateConstantBufferView(u64 heap, u32 slot, u64 resource, u64 offset,
                                               u32 size);
IMPORT u32 XenoraFrameCreateShaderResourceView(u64 heap, u32 slot, u64 resource, const u32 *desc);
IMPORT u32 XenoraFrameCreateSampler(u64 heap, u32 slot, const u32 *desc);
IMPORT u32 XenoraFrameCreateRenderTargetView(u64 heap, u32 slot, u64 resource);
IMPORT u32 XenoraFrameCreateDepthStencilView(u64 heap, u32 slot, u64 resource);
IMPORT u32 XenoraFrameCreatePipelineState(u64 device, const u32 *desc, u64 *state);
IMPORT u32 XenoraFrameDestroyPipelineState(u64 state);
IMPORT u32 XenoraFrameCreateCommandList(u64 device, u64 *list);
IMPORT u32 XenoraFrameCloseCommandList(u64 list);
IMPORT u32 XenoraFrameResetCommandList(u64 list);
IMPORT u32 XenoraFrameDestroyCommandList(u64 list);
IMPORT u32 XenoraFrameResourceBarrier(u64 list, u64 resource, u32 before, u32 after);
IMPORT u32 XenoraFrameCopyBufferRegion(u64 list, u64 dst, u64 dst_offset, u64 src,
                                       u64 src_offset, u64 size);
IMPORT u32 XenoraFrameCopyBufferToTexture(u64 list, const struct Footprint *footprint);
IMPORT u32 XenoraFrameCopyBufferToTextureRegion(u64 list, const struct Footprint *footprint,
                                                const u32 *region);
IMPORT u32 XenoraFrameCopyTextureToBuffer(u64 list, const struct Footprint *footprint);
IMPORT u32 XenoraFrameSetRenderTargets(u64 list, u64 rtv_heap, u32 rtv_slot, u64 dsv_heap,
                                       u32 dsv_slot);
IMPORT u32 XenoraFrameClearRenderTargetView(u64 list, u64 heap, u32 slot, const float *color);
IMPORT u32 XenoraFrameClearDepthStencilView(u64 list, u64 heap, u32 slot, u32 flags,
                                            u32 depth_bits, u32 stencil);
IMPORT u32 XenoraFrameSetViewport(u64 list, const float *viewport);
IMPORT u32 XenoraFrameSetPipelineState(u64 list, u64 state);
IMPORT u32 XenoraFrameSetDescriptorHeaps(u64 list, u64 views, u64 samplers);
IMPORT u32 XenoraFrameSetGraphicsConstantBuffer(u64 list, u32 parameter, u32 slot);
IMPORT u32 XenoraFrameSetGraphicsShaderResource(u64 list, u32 texture_register, u32 slot);
IMPORT u32 XenoraFrameSetGraphicsSampler(u64 list, u32 sampler_register, u32 slot);
IMPORT u32 XenoraFrameSetVertexBuffer(u64 list, u32 input, u64 resource, u64 offset, u64 size,
                                      u32 stride);
IMPORT u32 XenoraFrameSetIndexBuffer(u64 list, u64 resource, u64 offset, u64 size, u32 format);
IMPORT u32 XenoraFrameDrawInstanced(u64 list, u32 vertices, u32 instances, u32 start_vertex,
                                    u32 start_instance);
IMPORT u32 XenoraFrameDrawIndexedInstanced(u64 list, u32 indices, u32 instances, u32 start_index,
                                           u32 base_vertex, u32 start_instance);
IMPORT u32 XenoraFrameExecuteAsync(u64 queue, u64 list, u64 fence, u64 value);
IMPORT u32 XenoraFrameWaitFence(u64 fence, u64 value, u32 timeout_ms);

#define REQUIRE(condition) do { if (!(condition)) ExitProcess(__LINE__); } while (0)
#define OK(call) REQUIRE((call) == S_OK)

struct Report {
    u32 magic;
    u32 frames;
    u64 fence_value;
    u64 readback[FRAMES];
    u64 info[8];
    u64 memory[8];
};

_Static_assert(__builtin_offsetof(struct Report, readback) == 16, "readback offset");
_Static_assert(__builtin_offsetof(struct Report, info) == 40, "info offset");
_Static_assert(__builtin_offsetof(struct Report, memory) == 104, "memory offset");

#pragma section(".frame", read, write)
__declspec(allocate(".frame")) static struct Report report;

static const float camera_rows[3][16] = {
    {1.20628514f, 0.0f, -0.0f, -0.0f,
     0.0f, 1.8903399f, 1.01268209f, -0.472584974f,
     0.0f, -0.480225165f, 0.896420309f, 7.68736824f,
     0.0f, -0.472221413f, 0.88147997f, 8.05924544f},
    {1.13353725f, -0.0f, 0.412573817f, -0.0f,
     -0.346357673f, 1.8903399f, 0.951609884f, -0.472584974f,
     -0.306593802f, -0.480225165f, 0.842359549f, 7.68736824f,
     -0.301483906f, -0.472221413f, 0.828320223f, 8.05924544f},
    {1.09326562f, 0.0f, -0.50979813f, -0.0f,
     0.427977943f, 1.8903399f, 0.917801661f, -0.472584974f,
     0.378843593f, -0.480225165f, 0.812432706f, 7.68736824f,
     0.372529533f, -0.472221413f, 0.798892161f, 8.05924544f},
};
static const float cube_vertices[24][8] = {
    {1.0f, 1.0f, -1.0f, 1.0f, 0.823529412f, 0.235294118f, 0.235294118f, 1.0f},
    {1.0f, 1.0f, 1.0f, 1.0f, 0.823529412f, 0.235294118f, 0.235294118f, 1.0f},
    {1.0f, -1.0f, 1.0f, 1.0f, 0.823529412f, 0.235294118f, 0.235294118f, 1.0f},
    {1.0f, -1.0f, -1.0f, 1.0f, 0.823529412f, 0.235294118f, 0.235294118f, 1.0f},
    {-1.0f, 1.0f, 1.0f, 1.0f, 0.235294118f, 0.823529412f, 0.235294118f, 1.0f},
    {-1.0f, 1.0f, -1.0f, 1.0f, 0.235294118f, 0.823529412f, 0.235294118f, 1.0f},
    {-1.0f, -1.0f, -1.0f, 1.0f, 0.235294118f, 0.823529412f, 0.235294118f, 1.0f},
    {-1.0f, -1.0f, 1.0f, 1.0f, 0.235294118f, 0.823529412f, 0.235294118f, 1.0f},
    {-1.0f, 1.0f, 1.0f, 1.0f, 0.921568627f, 0.921568627f, 0.352941176f, 1.0f},
    {1.0f, 1.0f, 1.0f, 1.0f, 0.921568627f, 0.921568627f, 0.352941176f, 1.0f},
    {1.0f, 1.0f, -1.0f, 1.0f, 0.921568627f, 0.921568627f, 0.352941176f, 1.0f},
    {-1.0f, 1.0f, -1.0f, 1.0f, 0.921568627f, 0.921568627f, 0.352941176f, 1.0f},
    {1.0f, -1.0f, 1.0f, 1.0f, 0.352941176f, 0.352941176f, 0.921568627f, 1.0f},
    {-1.0f, -1.0f, 1.0f, 1.0f, 0.352941176f, 0.352941176f, 0.921568627f, 1.0f},
    {-1.0f, -1.0f, -1.0f, 1.0f, 0.352941176f, 0.352941176f, 0.921568627f, 1.0f},
    {1.0f, -1.0f, -1.0f, 1.0f, 0.352941176f, 0.352941176f, 0.921568627f, 1.0f},
    {1.0f, 1.0f, 1.0f, 1.0f, 0.784313725f, 0.392156863f, 0.862745098f, 1.0f},
    {-1.0f, 1.0f, 1.0f, 1.0f, 0.784313725f, 0.392156863f, 0.862745098f, 1.0f},
    {-1.0f, -1.0f, 1.0f, 1.0f, 0.784313725f, 0.392156863f, 0.862745098f, 1.0f},
    {1.0f, -1.0f, 1.0f, 1.0f, 0.784313725f, 0.392156863f, 0.862745098f, 1.0f},
    {-1.0f, 1.0f, -1.0f, 1.0f, 0.31372549f, 0.784313725f, 0.823529412f, 1.0f},
    {1.0f, 1.0f, -1.0f, 1.0f, 0.31372549f, 0.784313725f, 0.823529412f, 1.0f},
    {1.0f, -1.0f, -1.0f, 1.0f, 0.31372549f, 0.784313725f, 0.823529412f, 1.0f},
    {-1.0f, -1.0f, -1.0f, 1.0f, 0.31372549f, 0.784313725f, 0.823529412f, 1.0f},
};
static const unsigned short cube_indices[36] = {
    0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 8, 9, 10, 8, 10, 11, 12, 13, 14, 12, 14, 15, 16, 17, 18, 16, 18, 19, 20, 21, 22, 20, 22, 23
};

// Per frame: three cube records {offset, half size, tint}, then a neutral
// record for the draws without instancing, which start at record 3.
static const float records[FRAMES][4][8] = {
    {{-2.4f, 0.6f, 0.4f, 0.6f, 1.0f, 1.0f, 1.0f, 1.0f},
     {-0.25f, 0.45f, -0.9f, 0.45f, 1.0f, 1.0f, 1.0f, 1.0f},
     {1.6f, 0.8f, 1.2f, 0.8f, 1.0f, 0.8f, 0.6f, 1.0f},
     {0.0f, 0.0f, 0.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f}},
    {{-2.4f, 0.6f, 0.4f, 0.6f, 1.0f, 1.0f, 1.0f, 1.0f},
     {-0.25f, 1.25f, -0.9f, 0.45f, 1.0f, 1.0f, 1.0f, 1.0f},
     {1.3f, 0.8f, 1.2f, 0.8f, 1.0f, 0.8f, 0.6f, 1.0f},
     {0.0f, 0.0f, 0.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f}},
    {{-1.8f, 0.6f, 0.9f, 0.6f, 1.0f, 1.0f, 1.0f, 1.0f},
     {-0.25f, 0.45f, -0.9f, 0.45f, 1.0f, 1.0f, 1.0f, 1.0f},
     {1.6f, 1.4f, 1.2f, 0.8f, 1.0f, 0.8f, 0.6f, 1.0f},
     {0.0f, 0.0f, 0.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f}},
};
// SV_InstanceID moves each cube a further step along x.
static const float instance_step[4] = {0.35f, 0.0f, 0.0f, 0.0f};

// An orthographic light looking down: x and z over 5, depth (4 - y) / 8.
static const float light_rows[16] = {0.2f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f,    0.2f, 0.0f,
                                     0.0f, -0.125f, 0.0f, 0.5f, 0.0f, 0.0f, 0.0f, 1.0f};
static const float identity_rows[16] = {1.0f, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f,
                                        0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f};

// The ground, y = 0 for x and z in [-5, 5], with texture coordinates.
static const float ground_vertices[6][8] = {
    {-5.0f, 0.0f, 5.0f, 1.0f, 0.0f, 1.0f, 0.0f, 0.0f},
    {5.0f, 0.0f, 5.0f, 1.0f, 1.0f, 1.0f, 0.0f, 0.0f},
    {5.0f, 0.0f, -5.0f, 1.0f, 1.0f, 0.0f, 0.0f, 0.0f},
    {-5.0f, 0.0f, 5.0f, 1.0f, 0.0f, 1.0f, 0.0f, 0.0f},
    {5.0f, 0.0f, -5.0f, 1.0f, 1.0f, 0.0f, 0.0f, 0.0f},
    {-5.0f, 0.0f, -5.0f, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f},
};
// The fullscreen quad of the composite pass.
static const float quad_vertices[6][8] = {
    {-1.0f, 1.0f, 0.5f, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f},
    {1.0f, 1.0f, 0.5f, 1.0f, 1.0f, 0.0f, 0.0f, 0.0f},
    {1.0f, -1.0f, 0.5f, 1.0f, 1.0f, 1.0f, 0.0f, 0.0f},
    {-1.0f, 1.0f, 0.5f, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f},
    {1.0f, -1.0f, 0.5f, 1.0f, 1.0f, 1.0f, 0.0f, 0.0f},
    {-1.0f, -1.0f, 0.5f, 1.0f, 0.0f, 1.0f, 0.0f, 0.0f},
};

// Checker colours of each ground level, and the quadrant each frame writes.
static const u8 level_colors[TEXTURE_LEVELS][2][3] = {
    {{240, 240, 240}, {40, 40, 40}},   {{240, 200, 40}, {40, 40, 200}},
    {{200, 40, 200}, {40, 200, 40}},   {{120, 120, 40}, {40, 120, 120}},
    {{80, 80, 80}, {80, 80, 80}},
};
static const u8 quadrant_colors[FRAMES][3] = {{10, 200, 200}, {250, 120, 0}, {0, 90, 250}};
static const float ground_level[FRAMES] = {0.0f, 1.0f, 0.0f};

static const float sky[4] = {30.0f / 255.0f, 60.0f / 255.0f, 90.0f / 255.0f, 1.0f};
static const float shadow_viewport[6] = {0.0f, 0.0f, 512.0f, 512.0f, 0.0f, 1.0f};
static const float scene_viewport[6] = {0.0f, 0.0f, 640.0f, 360.0f, 0.0f, 1.0f};
static const float screen_viewport[6] = {0.0f, 0.0f, 1280.0f, 720.0f, 0.0f, 1.0f};

static void write_bytes(u8 *to, const void *from, u32 length) {
    const u8 *source = (const u8 *)from;
    volatile u8 *target = to;
    for (u32 i = 0; i < length; i++) {
        target[i] = source[i];
    }
}

static void fill(u8 *to, u32 length) {
    volatile u8 *target = to;
    for (u32 i = 0; i < length; i++) {
        target[i] = 0;
    }
}

static u32 level_offset(u32 level) {
    u32 offset = TEXTURE_LEVEL_0;
    for (u32 i = 0; i < level; i++) {
        u32 rows = TEXTURE_SIZE >> i;
        offset += (rows * 256u + 511u) / 512u * 512u;
    }
    return offset;
}

static void write_levels(u8 *upload) {
    for (u32 level = 0; level < TEXTURE_LEVELS; level++) {
        u32 size = TEXTURE_SIZE >> level;
        for (u32 y = 0; y < size; y++) {
            for (u32 x = 0; x < size; x++) {
                const u8 *color = level_colors[level][(x + y) & 1u];
                u8 texel[4] = {color[0], color[1], color[2], 255};
                write_bytes(upload + level_offset(level) + y * 256u + x * 4u, texel, 4);
            }
        }
    }
}

static void write_frame(u8 *upload, u32 frame) {
    u8 *constants = upload + FRAME_CONSTANTS(frame);
    fill(constants, 1024);
    write_bytes(constants, light_rows, 64);
    write_bytes(constants + 64, instance_step, 16);
    write_bytes(constants + 256, camera_rows[frame], 64);
    write_bytes(constants + 320, instance_step, 16);
    write_bytes(constants + 336, light_rows, 64);
    const float ground[8] = {1.0f, 1.0f, 1.0f, 1.0f, ground_level[frame], 0.01f, 0.5f, 0.0f};
    write_bytes(constants + 512, ground, 32);
    const float white[4] = {1.0f, 1.0f, 1.0f, 1.0f};
    write_bytes(constants + 768, white, 16);
    write_bytes(upload + INSTANCES(frame), records[frame], 128);
    const u8 *color = quadrant_colors[frame];
    const u8 texel[4] = {color[0], color[1], color[2], 255};
    for (u32 y = 0; y < 8; y++) {
        for (u32 x = 0; x < 8; x++) {
            write_bytes(upload + QUADRANT(frame) + y * 256u + x * 4u, texel, 4);
        }
    }
}

static u64 texture(u64 device, u32 width, u32 height, u32 levels, u32 format, u32 flags,
                   u32 state) {
    const u32 desc[6] = {width, height, levels, format, flags, state};
    u64 resource;
    OK(XenoraFrameCreateTexture2D(device, desc, &resource));
    return resource;
}

static void view(u64 heap, u32 slot, u64 resource, u32 format, u32 levels) {
    const u32 desc[3] = {format, 0, levels};
    OK(XenoraFrameCreateShaderResourceView(heap, slot, resource, desc));
}

static u64 pipeline(u64 device, const u32 *desc) {
    u64 state;
    OK(XenoraFrameCreatePipelineState(device, desc, &state));
    return state;
}

struct Scene {
    u64 upload, geometry, ground, shadow, color, depth, screen;
    u64 views, samplers, targets, depths;
    u64 shadow_pipeline, ground_pipeline, cube_pipeline, composite_pipeline;
    u64 readback[FRAMES];
};

static void barrier(u64 list, u64 resource, u32 before, u32 after) {
    OK(XenoraFrameResourceBarrier(list, resource, before, after));
}

static void constants(u64 list, u32 vertex_slot, u32 pixel_slot) {
    OK(XenoraFrameSetGraphicsConstantBuffer(list, 0, vertex_slot));
    OK(XenoraFrameSetGraphicsConstantBuffer(list, 1, pixel_slot));
}

static void cubes(u64 list, const struct Scene *scene) {
    OK(XenoraFrameSetVertexBuffer(list, 0, scene->geometry, CUBE_VERTICES, 768, 32));
    OK(XenoraFrameSetIndexBuffer(list, scene->geometry, CUBE_INDICES, 72, R16_UINT));
    OK(XenoraFrameDrawIndexedInstanced(list, 36, 3, 0, 0, 0));
}

static void record(u64 list, const struct Scene *scene, u32 frame) {
    const struct Footprint quadrant = {scene->upload, QUADRANT(frame), 256, 0, scene->ground};
    const u32 region[4] = {0, 0, 8, 8};
    if (frame == 0) {
        barrier(list, scene->geometry, STATE_COMMON, STATE_COPY_DEST);
        OK(XenoraFrameCopyBufferRegion(list, scene->geometry, 0, scene->upload, GEOMETRY,
                                       GEOMETRY_BYTES));
        barrier(list, scene->geometry, STATE_COPY_DEST, STATE_VERTEX_AND_INDEX);
        for (u32 level = 0; level < TEXTURE_LEVELS; level++) {
            const struct Footprint whole = {scene->upload, level_offset(level), 256, level,
                                            scene->ground};
            OK(XenoraFrameCopyBufferToTexture(list, &whole));
        }
    } else {
        barrier(list, scene->ground, STATE_PIXEL_RESOURCE, STATE_COPY_DEST);
    }
    OK(XenoraFrameCopyBufferToTextureRegion(list, &quadrant, region));
    barrier(list, scene->ground, STATE_COPY_DEST, STATE_PIXEL_RESOURCE);

    // Pass 1: the shadow map.
    if (frame != 0) {
        barrier(list, scene->shadow, STATE_PIXEL_RESOURCE, STATE_DEPTH_WRITE);
    }
    OK(XenoraFrameSetDescriptorHeaps(list, scene->views, scene->samplers));
    OK(XenoraFrameSetRenderTargets(list, 0, 0, scene->depths, 0));
    OK(XenoraFrameClearDepthStencilView(list, scene->depths, 0, 1, 0x3f800000u, 0));
    OK(XenoraFrameSetViewport(list, shadow_viewport));
    OK(XenoraFrameSetPipelineState(list, scene->shadow_pipeline));
    constants(list, LIGHT_MATRIX_VIEW(frame), CUBE_CONSTANTS_VIEW(frame));
    OK(XenoraFrameSetVertexBuffer(list, 1, scene->upload, INSTANCES(frame), 128, 32));
    cubes(list, scene);
    barrier(list, scene->shadow, STATE_DEPTH_WRITE, STATE_PIXEL_RESOURCE);

    // Pass 2: the scene.
    if (frame != 0) {
        barrier(list, scene->color, STATE_PIXEL_RESOURCE, STATE_RENDER_TARGET);
    }
    OK(XenoraFrameSetRenderTargets(list, scene->targets, 0, scene->depths, 1));
    OK(XenoraFrameClearRenderTargetView(list, scene->targets, 0, sky));
    OK(XenoraFrameClearDepthStencilView(list, scene->depths, 1, 1, 0x3f800000u, 0));
    OK(XenoraFrameSetViewport(list, scene_viewport));
    OK(XenoraFrameSetPipelineState(list, scene->ground_pipeline));
    constants(list, CAMERA_MATRIX_VIEW(frame), GROUND_CONSTANTS_VIEW(frame));
    OK(XenoraFrameSetGraphicsShaderResource(list, 0, GROUND_TEXTURE_VIEW));
    OK(XenoraFrameSetGraphicsShaderResource(list, 1, SHADOW_VIEW));
    OK(XenoraFrameSetGraphicsSampler(list, 0, 0));
    OK(XenoraFrameSetVertexBuffer(list, 0, scene->geometry, GROUND_VERTICES, 192, 32));
    OK(XenoraFrameDrawInstanced(list, 6, 1, 0, 3));
    OK(XenoraFrameSetPipelineState(list, scene->cube_pipeline));
    constants(list, CAMERA_MATRIX_VIEW(frame), CUBE_CONSTANTS_VIEW(frame));
    cubes(list, scene);
    barrier(list, scene->color, STATE_RENDER_TARGET, STATE_PIXEL_RESOURCE);

    // Pass 3: the composite and the readback.
    OK(XenoraFrameSetRenderTargets(list, scene->targets, 1, 0, 0));
    OK(XenoraFrameSetViewport(list, screen_viewport));
    OK(XenoraFrameSetPipelineState(list, scene->composite_pipeline));
    constants(list, COMPOSITE_MATRIX_VIEW, WHITE_VIEW);
    OK(XenoraFrameSetGraphicsShaderResource(list, 0, SCENE_VIEW));
    OK(XenoraFrameSetVertexBuffer(list, 0, scene->geometry, QUAD_VERTICES, 192, 32));
    OK(XenoraFrameDrawInstanced(list, 6, 1, 0, 3));
    barrier(list, scene->screen, STATE_RENDER_TARGET, STATE_COPY_SOURCE);
    const struct Footprint readback = {scene->readback[frame], 0, SCREEN_PITCH, 0, scene->screen};
    OK(XenoraFrameCopyTextureToBuffer(list, &readback));
    barrier(list, scene->screen, STATE_COPY_SOURCE, STATE_RENDER_TARGET);
}

static void setup(u64 device, struct Scene *scene, u8 **upload) {
    OK(XenoraFrameCreateBuffer(device, UPLOAD_HEAP, UPLOAD_BYTES, &scene->upload));
    OK(XenoraFrameMap(scene->upload, upload));
    OK(XenoraFrameCreateBuffer(device, DEFAULT_HEAP, GEOMETRY_BYTES + 56, &scene->geometry));
    scene->ground = texture(device, TEXTURE_SIZE, TEXTURE_SIZE, TEXTURE_LEVELS, RGBA8, 0,
                            STATE_COPY_DEST);
    scene->shadow = texture(device, SHADOW_SIZE, SHADOW_SIZE, 1, D32_FLOAT, 2, STATE_DEPTH_WRITE);
    scene->color = texture(device, SCENE_WIDTH, SCENE_HEIGHT, 1, RGBA8, 1, STATE_RENDER_TARGET);
    scene->depth = texture(device, SCENE_WIDTH, SCENE_HEIGHT, 1, D32_FLOAT, 2,
                           STATE_DEPTH_WRITE);
    scene->screen = texture(device, SCREEN_WIDTH, SCREEN_HEIGHT, 1, RGBA8, 1,
                            STATE_RENDER_TARGET);
    for (u32 frame = 0; frame < FRAMES; frame++) {
        OK(XenoraFrameCreateBuffer(device, READBACK_HEAP, SCREEN_PITCH * SCREEN_HEIGHT,
                                   &scene->readback[frame]));
        u8 *pixels;
        OK(XenoraFrameMap(scene->readback[frame], &pixels));
        report.readback[frame] = (u64)pixels;
    }

    write_bytes(*upload + GEOMETRY + CUBE_VERTICES, cube_vertices, 768);
    write_bytes(*upload + GEOMETRY + GROUND_VERTICES, ground_vertices, 192);
    write_bytes(*upload + GEOMETRY + QUAD_VERTICES, quad_vertices, 192);
    write_bytes(*upload + GEOMETRY + CUBE_INDICES, cube_indices, 72);
    write_levels(*upload);
    fill(*upload + COMPOSITE_MATRIX, 512);
    write_bytes(*upload + COMPOSITE_MATRIX, identity_rows, 64);
    const float white[4] = {1.0f, 1.0f, 1.0f, 1.0f};
    write_bytes(*upload + WHITE_CONSTANTS, white, 16);

    OK(XenoraFrameCreateDescriptorHeap(device, 0, VIEW_COUNT, &scene->views));
    OK(XenoraFrameCreateDescriptorHeap(device, 1, 1, &scene->samplers));
    OK(XenoraFrameCreateDescriptorHeap(device, 2, 2, &scene->targets));
    OK(XenoraFrameCreateDescriptorHeap(device, 3, 2, &scene->depths));
    for (u32 frame = 0; frame < FRAMES; frame++) {
        for (u32 index = 0; index < 4; index++) {
            OK(XenoraFrameCreateConstantBufferView(scene->views, frame * 4u + index,
                                                   scene->upload,
                                                   FRAME_CONSTANTS(frame) + index * 256u, 256));
        }
    }
    OK(XenoraFrameCreateConstantBufferView(scene->views, COMPOSITE_MATRIX_VIEW, scene->upload,
                                           COMPOSITE_MATRIX, 256));
    OK(XenoraFrameCreateConstantBufferView(scene->views, WHITE_VIEW, scene->upload,
                                           WHITE_CONSTANTS, 256));
    view(scene->views, GROUND_TEXTURE_VIEW, scene->ground, RGBA8, 0xffffffffu);
    view(scene->views, SHADOW_VIEW, scene->shadow, R32_FLOAT, 1);
    view(scene->views, SCENE_VIEW, scene->color, RGBA8, 1);
    // D3D12_SAMPLER_DESC: point filters, wrap addressing, levels 0 to 1000.
    const u32 sampler[13] = {0, 1, 1, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0x447a0000u};
    OK(XenoraFrameCreateSampler(scene->samplers, 0, sampler));
    OK(XenoraFrameCreateRenderTargetView(scene->targets, 0, scene->color));
    OK(XenoraFrameCreateRenderTargetView(scene->targets, 1, scene->screen));
    OK(XenoraFrameCreateDepthStencilView(scene->depths, 0, scene->shadow));
    OK(XenoraFrameCreateDepthStencilView(scene->depths, 1, scene->depth));

    // {program, colour, depth, test, write, LESS, cull, ccw, stencil, 0}
    static const u32 shadow_desc[10] = {0, 0, D32_FLOAT, 1, 1, 2, 3, 0, 0, 0};
    static const u32 ground_desc[10] = {2, RGBA8, D32_FLOAT, 1, 1, 2, 0, 0, 0, 0};
    static const u32 cube_desc[10] = {0, RGBA8, D32_FLOAT, 1, 1, 2, 3, 0, 0, 0};
    static const u32 composite_desc[10] = {1, RGBA8, 0, 0, 0, 0, 0, 0, 0, 0};
    scene->shadow_pipeline = pipeline(device, shadow_desc);
    scene->ground_pipeline = pipeline(device, ground_desc);
    scene->cube_pipeline = pipeline(device, cube_desc);
    scene->composite_pipeline = pipeline(device, composite_desc);
}

static void release(const struct Scene *scene) {
    const u64 heaps[4] = {scene->views, scene->samplers, scene->targets, scene->depths};
    for (u32 i = 0; i < 4; i++) {
        OK(XenoraFrameDestroyDescriptorHeap(heaps[i]));
    }
    const u64 states[4] = {scene->shadow_pipeline, scene->ground_pipeline, scene->cube_pipeline,
                           scene->composite_pipeline};
    for (u32 i = 0; i < 4; i++) {
        OK(XenoraFrameDestroyPipelineState(states[i]));
    }
    const u64 resources[7] = {scene->upload, scene->geometry, scene->ground, scene->shadow,
                              scene->color,  scene->depth,    scene->screen};
    for (u32 i = 0; i < 7; i++) {
        OK(XenoraFrameDestroyResource(resources[i]));
    }
}

void __declspec(noreturn) entry(void) {
    u64 device, queue, fence, list, completed;
    static struct Scene scene;
    u8 *upload;
    OK(XenoraCreateDevice(&device));
    OK(XenoraCreateCommandQueue(device, 0, &queue));
    OK(XenoraCreateFence(device, 0, &fence));
    setup(device, &scene, &upload);
    OK(XenoraFrameCreateCommandList(device, &list));

    for (u32 frame = 0; frame < FRAMES; frame++) {
        write_frame(upload, frame);
        if (frame != 0) {
            OK(XenoraFrameResetCommandList(list));
        }
        record(list, &scene, frame);
        OK(XenoraFrameCloseCommandList(list));
        OK(XenoraFrameExecuteAsync(queue, list, fence, frame + 1));
    }
    OK(XenoraFrameWaitFence(fence, FRAMES, 10000));
    OK(XenoraGetFenceCompletedValue(fence, &completed));
    REQUIRE(completed == FRAMES);
    // A queue signal follows the collected frames; on a device it completes
    // asynchronously, so wait for it.
    OK(XenoraQueueSignal(queue, fence, FRAMES + 1));
    OK(XenoraFrameWaitFence(fence, FRAMES + 1, 1000));
    OK(XenoraGetFenceCompletedValue(fence, &completed));
    REQUIRE(completed == FRAMES + 1);
    REQUIRE(XenoraFrameExecuteAsync(queue, list, fence, 1) == E_INVALIDARG);
    REQUIRE(XenoraDestroyDevice(device) == E_ACCESSDENIED);

    OK(XenoraFrameGetInfo(report.info));
    OK(XenoraFrameDestroyCommandList(list));
    release(&scene);
    OK(XenoraDestroyFence(fence));
    OK(XenoraDestroyCommandQueue(queue));
    // The readback buffers are left alive for the test, so the device is too.
    REQUIRE(XenoraDestroyDevice(device) == E_ACCESSDENIED);
    OK(XenoraFrameGetMemoryInfo(report.memory));
    report.fence_value = completed;
    report.frames = FRAMES;
    report.magic = 0x4d415246u;
    ExitProcess(0);
}

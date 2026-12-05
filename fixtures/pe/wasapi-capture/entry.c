// SPDX-License-Identifier: GPL-3.0-or-later

// Original program driving event-driven WASAPI render, render loopback,
// synthetic capture and the stream clock through guest COM vtables. Contracts:
// Microsoft Learn mmdeviceapi.h, audioclient.h and audiosessiontypes.h.
// The exit code is the line of the first check that failed. Time only moves
// while every guest thread waits, so one wake is one 10 ms device period.
typedef unsigned int UINT;
typedef unsigned short WORD;
typedef unsigned char BYTE;
typedef unsigned long long U64;
typedef int HRESULT;

typedef struct {
    UINT a;
    WORD b, c;
    BYTE d[8];
} GUID;

typedef struct Object Object;
struct Object { void **vt; };

__declspec(dllimport) HRESULT CoInitializeEx(void *, UINT);
__declspec(dllimport) void CoUninitialize(void);
__declspec(dllimport) HRESULT CoCreateInstance(const GUID *, void *, UINT, const GUID *, void **);
__declspec(dllimport) void CoTaskMemFree(void *);
__declspec(dllimport) void ExitProcess(UINT);
__declspec(dllimport) void Sleep(UINT);
__declspec(dllimport) void *CreateEventW(void *, int, int, const WORD *);
__declspec(dllimport) void *CreateSemaphoreW(void *, int, int, const WORD *);
__declspec(dllimport) int CloseHandle(void *);
__declspec(dllimport) UINT WaitForSingleObject(void *, UINT);
__declspec(dllimport) void *CreateThread(void *, U64, UINT (*)(void *), void *, UINT, UINT *);
__declspec(dllimport) int GetExitCodeThread(void *, UINT *);
__declspec(dllimport) int QueryPerformanceCounter(U64 *);

static const GUID clsid = {0xbcde0395, 0xe52f, 0x467c, {0x8e,0x3d,0xc4,0x57,0x92,0x91,0x69,0x2e}};
static const GUID unknown_iid = {0x00000000, 0x0000, 0x0000, {0xc0,0,0,0,0,0,0,0x46}};
static const GUID enumerator_iid = {0xa95664d2, 0x9614, 0x4f35, {0xa7,0x46,0xde,0x8d,0xb6,0x36,0x17,0xe6}};
static const GUID client_iid = {0x1cb9ad4c, 0xdbfa, 0x4c32, {0xb1,0x78,0xc2,0xf5,0x68,0xa7,0x03,0xb2}};
static const GUID render_iid = {0xf294acfc, 0x3146, 0x4483, {0xa7,0xbf,0xad,0xdc,0xa7,0xc2,0x60,0xe2}};
static const GUID capture_iid = {0xc8adbd64, 0xe71e, 0x48a0, {0xa4,0xde,0x18,0x5c,0x39,0x5c,0xd3,0x17}};
static const GUID clock_iid = {0xcd63314f, 0x3fba, 0x4a1b, {0x81,0x2c,0xef,0x96,0x35,0x87,0x28,0xe7}};

typedef HRESULT (*Query)(Object *, const GUID *, Object **);
typedef UINT (*Release)(Object *);
typedef HRESULT (*DefaultEndpoint)(Object *, UINT, UINT, Object **);
typedef HRESULT (*Activate)(Object *, const GUID *, UINT, void *, Object **);
typedef HRESULT (*MixFormat)(Object *, void **);
typedef HRESULT (*Initialize)(Object *, UINT, UINT, U64, U64, const void *, const GUID *);
typedef HRESULT (*GetValue)(Object *, UINT *);
typedef HRESULT (*Method)(Object *);
typedef HRESULT (*SetEventHandle)(Object *, void *);
typedef HRESULT (*GetService)(Object *, const GUID *, Object **);
typedef HRESULT (*RenderBuffer)(Object *, UINT, BYTE **);
typedef HRESULT (*RenderRelease)(Object *, UINT, UINT);
typedef HRESULT (*CaptureBuffer)(Object *, BYTE **, UINT *, UINT *, U64 *, U64 *);
typedef HRESULT (*CaptureRelease)(Object *, UINT);
typedef HRESULT (*GetU64)(Object *, U64 *);
typedef HRESULT (*GetPosition)(Object *, U64 *, U64 *);

#define CHECK(condition) do { if (!(condition)) ExitProcess(__LINE__); } while (0)
#define CALL(object, slot, type) ((type)((object)->vt[slot]))
#define HR(value) ((HRESULT)(value))

#define QUERY(o, iid, out) CALL(o, 0, Query)(o, iid, out)
#define RELEASE(o) CALL(o, 2, Release)(o)
#define INITIALIZE(c, share, flags, duration, format) \
    CALL(c, 3, Initialize)(c, share, flags, duration, 0, format, 0)
#define PADDING(c, out) CALL(c, 6, GetValue)(c, out)
#define START(c) CALL(c, 10, Method)(c)
#define STOP(c) CALL(c, 11, Method)(c)
#define RESET(c) CALL(c, 12, Method)(c)
#define SET_EVENT(c, h) CALL(c, 13, SetEventHandle)(c, h)
#define SERVICE(c, iid, out) CALL(c, 14, GetService)(c, iid, out)
#define CAPTURE_GET(s, d, n, f, p, t) CALL(s, 3, CaptureBuffer)(s, d, n, f, p, t)
#define CAPTURE_RELEASE(s, n) CALL(s, 4, CaptureRelease)(s, n)
#define NEXT_PACKET(s, out) CALL(s, 5, GetValue)(s, out)

enum {
    LOOPBACK = 0x20000,
    EVENTCALLBACK = 0x40000,
    DISCONTINUITY = 1,
    SILENT = 2,
    PERIOD = 480,
    TOTAL = 4800,          // ten periods of ramp
    BYTES_PER_FRAME = 8,   // the float stereo mix format
    TIMEOUT_MS = 2000,
    WAIT_TIMEOUT = 258,
};
#define PERIOD_TICKS 100000ULL // 10 ms in 100 ns units

static Object *render_client, *render, *render_clock;
static void *render_event;
static UINT written;

static UINT bits(float value) {
    union { float f; UINT u; } view;
    view.f = value;
    return view.u;
}

// A ramp with no zero sample, so every frame identifies its stream position.
static float left_sample(UINT frame) { return (float)(frame + 1) / 16384.0f; }
static float right_sample(UINT frame) { return (float)(frame + 1) / -32768.0f; }

static void write_ramp(UINT frames) {
    BYTE *data = 0;
    CHECK(CALL(render, 3, RenderBuffer)(render, frames, &data) == 0 && data);
    UINT *words = (UINT *)data;
    for (UINT frame = 0; frame < frames; ++frame) {
        words[frame * 2] = bits(left_sample(written + frame));
        words[frame * 2 + 1] = bits(right_sample(written + frame));
    }
    CHECK(CALL(render, 4, RenderRelease)(render, frames, 0) == 0);
    written += frames;
}

static U64 position_of(Object *clock, U64 *time) {
    U64 position = ~0ULL;
    CHECK(CALL(clock, 4, GetPosition)(clock, &position, time) == 0);
    return position;
}

// The audio thread: blocked on the stream event, refilling after each period.
static UINT render_thread(void *unused) {
    (void)unused;
    U64 time = 0, previous = 0;
    UINT padding = ~0U;
    for (;;) {
        CHECK(WaitForSingleObject(render_event, TIMEOUT_MS) == 0);
        // The event is auto-reset and the next period has not happened.
        CHECK(WaitForSingleObject(render_event, 0) == WAIT_TIMEOUT);
        CHECK(PADDING(render_client, &padding) == 0 && padding == 0);
        // Exactly the frames the device consumed, stamped by its period.
        CHECK(position_of(render_clock, &time) == (U64)written * BYTES_PER_FRAME);
        CHECK(previous == 0 || time == previous + PERIOD_TICKS);
        previous = time;
        if (written == TOTAL)
            return 7;
        write_ramp(PERIOD);
    }
}

// Reads one packet and checks every field. `first` is the ramp frame expected
// at the packet start, or negative for a packet of zeros.
static U64 read_packet(Object *client, Object *capture, U64 position, UINT flags, int first) {
    BYTE *data = 0;
    UINT frames = 0, got_flags = ~0U, size = 0, padding = 0;
    U64 got_position = ~0ULL, time = 0;
    CHECK(NEXT_PACKET(capture, &size) == 0 && size == PERIOD);
    CHECK(PADDING(client, &padding) == 0 && padding == PERIOD);
    CHECK(CAPTURE_GET(capture, &data, &frames, &got_flags, &got_position, &time) == 0);
    CHECK(data && frames == PERIOD);
    CHECK(got_flags == flags);
    CHECK(got_position == position);
    const UINT *words = (const UINT *)data;
    for (UINT frame = 0; frame < frames; ++frame) {
        UINT left = first < 0 ? 0 : bits(left_sample((UINT)first + frame));
        UINT right = first < 0 ? 0 : bits(right_sample((UINT)first + frame));
        CHECK(words[frame * 2] == left && words[frame * 2 + 1] == right);
    }
    CHECK(CAPTURE_RELEASE(capture, frames) == 0);
    return time;
}

static void expect_empty(Object *capture) {
    BYTE *data = (BYTE *)1;
    UINT frames = ~0U, flags = ~0U;
    U64 position = 99, time = 99;
    CHECK(NEXT_PACKET(capture, &frames) == 0 && frames == 0);
    frames = ~0U;
    CHECK(CAPTURE_GET(capture, &data, &frames, &flags, &position, &time) == HR(0x08890001));
    CHECK(frames == 0 && data == (BYTE *)1 && position == 99 && time == 99);
    CHECK(CAPTURE_RELEASE(capture, 0) == 0);
}

static Object *activate(Object *device) {
    Object *client = 0;
    CHECK(CALL(device, 3, Activate)(device, &client_iid, 1, 0, &client) == 0);
    return client;
}

void entry(void) {
    Object *enumerator = 0, *speakers = 0, *microphone = 0, *missing = (Object *)1;
    Object *loopback_client, *capture_client, *small_client, *polled_client, *wrong_client;
    Object *loopback = 0, *capture = 0, *small = 0, *service = (Object *)1;
    Object *clock = 0, *again = 0, *identity = 0, *loopback_clock = 0;
    void *format = 0;
    UINT value = 0, exit_code = 0;
    U64 frequency = 0, time = 0, stopped_time = 0, now = 0;

    CHECK(CoInitializeEx(0, 0) == 0);
    CHECK(CoCreateInstance(&clsid, 0, 1, &enumerator_iid, (void **)&enumerator) == 0);
    // eAll is not an endpoint, and there are three roles.
    CHECK(CALL(enumerator, 4, DefaultEndpoint)(enumerator, 2, 0, &missing) == HR(0x80070057));
    CHECK(missing == 0);
    CHECK(CALL(enumerator, 4, DefaultEndpoint)(enumerator, 0, 3, &missing) == HR(0x80070057));
    CHECK(CALL(enumerator, 4, DefaultEndpoint)(enumerator, 0, 0, &speakers) == 0);
    CHECK(CALL(enumerator, 4, DefaultEndpoint)(enumerator, 1, 2, &microphone) == 0);
    CHECK(speakers != microphone);

    render_client = activate(speakers);
    loopback_client = activate(speakers);
    polled_client = activate(speakers);
    capture_client = activate(microphone);
    small_client = activate(microphone);
    wrong_client = activate(microphone);
    CHECK(CALL(render_client, 8, MixFormat)(render_client, &format) == 0);

    render_event = CreateEventW(0, 0, 0, 0);
    CHECK(render_event);
    CHECK(SET_EVENT(render_client, render_event) == HR(0x88890001));
    // Loopback exists only for shared streams on a rendering endpoint.
    CHECK(INITIALIZE(wrong_client, 0, LOOPBACK, 0, format) == HR(0x88890003));
    CHECK(INITIALIZE(wrong_client, 1, LOOPBACK, 0, format) == HR(0x80070057));

    CHECK(INITIALIZE(render_client, 0, EVENTCALLBACK, 0, format) == 0);
    CHECK(START(render_client) == HR(0x88890014));
    CHECK(SET_EVENT(render_client, 0) == HR(0x80070057));
    void *closed = CreateEventW(0, 0, 0, 0);
    CHECK(closed && CloseHandle(closed));
    CHECK(SET_EVENT(render_client, closed) == HR(0x80070057));
    void *semaphore = CreateSemaphoreW(0, 0, 1, 0);
    CHECK(semaphore);
    CHECK(SET_EVENT(render_client, semaphore) == HR(0x80070057));
    CHECK(START(render_client) == HR(0x88890014));
    CHECK(SET_EVENT(render_client, render_event) == 0);

    CHECK(INITIALIZE(polled_client, 0, 0, 0, format) == 0);
    CHECK(SET_EVENT(polled_client, render_event) == HR(0x88890011));
    CHECK(SERVICE(polled_client, &capture_iid, &service) == HR(0x88890003));
    CHECK(service == 0);
    CHECK(SERVICE(render_client, &capture_iid, &service) == HR(0x88890003));
    CHECK(SERVICE(render_client, &enumerator_iid, &service) == HR(0x80004002));

    void *loopback_event = CreateEventW(0, 0, 0, 0);
    void *capture_event = CreateEventW(0, 0, 0, 0);
    CHECK(loopback_event && capture_event);
    CHECK(INITIALIZE(loopback_client, 0, LOOPBACK | EVENTCALLBACK, 1000000, format) == 0);
    CHECK(SERVICE(loopback_client, &render_iid, &service) == HR(0x88890003));
    CHECK(START(loopback_client) == HR(0x88890014));
    CHECK(SET_EVENT(loopback_client, loopback_event) == 0);
    CHECK(INITIALIZE(capture_client, 0, EVENTCALLBACK, 1000000, format) == 0);
    CHECK(SERVICE(capture_client, &render_iid, &service) == HR(0x88890003));
    CHECK(SET_EVENT(capture_client, capture_event) == 0);
    CHECK(INITIALIZE(small_client, 0, 0, 0, format) == 0);
    CHECK(CALL(small_client, 4, GetValue)(small_client, &value) == 0 && value == PERIOD);

    CHECK(SERVICE(render_client, &render_iid, &render) == 0);
    CHECK(SERVICE(loopback_client, &capture_iid, &loopback) == 0);
    CHECK(SERVICE(capture_client, &capture_iid, &capture) == 0);
    CHECK(SERVICE(small_client, &capture_iid, &small) == 0);

    // The clock is a service and a second interface of its client.
    CHECK(QUERY(render_client, &clock_iid, &clock) == 0 && clock);
    CHECK(SERVICE(render_client, &clock_iid, &again) == 0 && again == clock);
    CHECK(QUERY(clock, &unknown_iid, &identity) == 0 && identity == render_client);
    CHECK(RELEASE(identity) > 0);
    render_clock = clock;
    CHECK(SERVICE(loopback_client, &clock_iid, &loopback_clock) == 0);
    CHECK(CALL(clock, 3, GetU64)(clock, &frequency) == 0);
    CHECK(frequency == 48000ULL * BYTES_PER_FRAME);
    CHECK(CALL(clock, 5, GetValue)(clock, &value) == 0 && value == 1);
    CHECK(CALL(clock, 3, GetU64)(clock, 0) == HR(0x80004003));
    CHECK(CALL(clock, 4, GetPosition)(clock, 0, &time) == HR(0x80004003));
    CHECK(position_of(clock, 0) == 0);

    // Phase 1: ten periods of ramp from a dedicated event-driven thread.
    write_ramp(PERIOD);
    CHECK(START(loopback_client) == 0);
    CHECK(START(capture_client) == 0);
    CHECK(START(render_client) == 0);
    CHECK(START(render_client) == HR(0x88890005));
    CHECK(position_of(clock, 0) == 0);
    void *thread = CreateThread(0, 0, render_thread, 0, 0, 0);
    CHECK(thread);
    U64 previous = 0;
    for (UINT period = 0; period < TOTAL / PERIOD; ++period) {
        CHECK(WaitForSingleObject(loopback_event, TIMEOUT_MS) == 0);
        CHECK(WaitForSingleObject(capture_event, TIMEOUT_MS) == 0);
        U64 frame = (U64)period * PERIOD;
        // Loopback holds exactly what was rendered; the microphone is silent.
        U64 recorded = read_packet(loopback_client, loopback, frame, 0, (int)frame);
        CHECK(previous == 0 || recorded == previous + PERIOD_TICKS);
        previous = recorded;
        CHECK(position_of(clock, &time) == (frame + PERIOD) * BYTES_PER_FRAME);
        CHECK(time == recorded);
        CHECK(QueryPerformanceCounter(&now) && time <= now);
        CHECK(read_packet(capture_client, capture, frame, SILENT, -1) == recorded);
        expect_empty(loopback);
    }
    CHECK(WaitForSingleObject(thread, TIMEOUT_MS) == 0);
    CHECK(GetExitCodeThread(thread, &exit_code) && exit_code == 7);

    // Phase 2: Stop freezes the render clock while the device keeps running.
    CHECK(STOP(render_client) == 0);
    CHECK(STOP(render_client) == 1);
    CHECK(position_of(clock, &stopped_time) == (U64)TOTAL * BYTES_PER_FRAME);
    CHECK(START(small_client) == 0);
    Sleep(55); // five periods
    CHECK(position_of(clock, &time) == (U64)TOTAL * BYTES_PER_FRAME);
    CHECK(time == stopped_time + 550000);
    for (UINT period = 0; period < 5; ++period) {
        U64 frame = TOTAL + (U64)period * PERIOD;
        read_packet(loopback_client, loopback, frame, SILENT, -1);
        read_packet(capture_client, capture, frame, SILENT, -1);
    }
    expect_empty(loopback);
    CHECK(position_of(loopback_clock, 0) == (U64)(TOTAL + 5 * PERIOD) * BYTES_PER_FRAME);

    // A one-period buffer kept the first packet and lost the four after it.
    BYTE *data = 0, *second = 0;
    UINT frames = 0, flags = 0;
    U64 position = ~0ULL;
    CHECK(CAPTURE_GET(small, &data, &frames, &flags, &position, 0) == 0);
    CHECK(frames == PERIOD && flags == SILENT && position == 0);
    CHECK(CAPTURE_GET(small, &second, &frames, &flags, 0, 0) == HR(0x88890007));
    CHECK(CAPTURE_RELEASE(small, 1) == HR(0x88890009));
    CHECK(CAPTURE_RELEASE(small, 0) == 0); // keeps the packet
    position = ~0ULL;
    CHECK(CAPTURE_GET(small, &data, &frames, &flags, &position, 0) == 0 && position == 0);
    CHECK(CAPTURE_RELEASE(small, PERIOD) == 0);
    CHECK(CAPTURE_RELEASE(small, PERIOD) == HR(0x88890007));
    CHECK(CAPTURE_GET(small, 0, &frames, &flags, 0, 0) == HR(0x80004003));
    expect_empty(small);
    CHECK(CAPTURE_RELEASE(small, 0) == HR(0x88890007));
    Sleep(10); // one period
    read_packet(small_client, small, 5 * PERIOD, SILENT | DISCONTINUITY, -1);

    // Phase 3: a stop and start breaks the continuity but not the position.
    read_packet(capture_client, capture, TOTAL + 5 * PERIOD, SILENT, -1);
    CHECK(STOP(capture_client) == 0);
    CHECK(START(capture_client) == 0);
    Sleep(10);
    read_packet(capture_client, capture, TOTAL + 6 * PERIOD, SILENT | DISCONTINUITY, -1);

    // Phase 4: Start without Reset resumes the render position.
    CHECK(WaitForSingleObject(render_event, 0) == WAIT_TIMEOUT);
    write_ramp(PERIOD);
    CHECK(START(render_client) == 0);
    CHECK(position_of(clock, 0) == (U64)TOTAL * BYTES_PER_FRAME);
    CHECK(WaitForSingleObject(render_event, TIMEOUT_MS) == 0);
    CHECK(position_of(clock, 0) == (U64)(TOTAL + PERIOD) * BYTES_PER_FRAME);
    read_packet(loopback_client, loopback, TOTAL + 5 * PERIOD, SILENT, -1);
    read_packet(loopback_client, loopback, TOTAL + 6 * PERIOD, SILENT, -1);
    read_packet(loopback_client, loopback, TOTAL + 7 * PERIOD, 0, TOTAL);

    // Phase 5: only Reset returns a stream to its start.
    CHECK(RESET(render_client) == HR(0x88890005));
    CHECK(STOP(render_client) == 0);
    CHECK(RESET(render_client) == 0);
    CHECK(position_of(clock, 0) == 0);
    CHECK(PADDING(render_client, &value) == 0 && value == 0);
    written = 0;
    write_ramp(PERIOD);
    CHECK(START(render_client) == 0);
    CHECK(WaitForSingleObject(render_event, TIMEOUT_MS) == 0);
    CHECK(position_of(clock, 0) == (U64)PERIOD * BYTES_PER_FRAME);
    // The clock counts consumed frames: a short buffer moves it by its length,
    // and an empty one leaves it while the period's time still advances.
    write_ramp(100);
    CHECK(WaitForSingleObject(render_event, TIMEOUT_MS) == 0);
    CHECK(position_of(clock, &stopped_time) == (U64)(PERIOD + 100) * BYTES_PER_FRAME);
    CHECK(WaitForSingleObject(render_event, TIMEOUT_MS) == 0);
    CHECK(position_of(clock, &time) == (U64)(PERIOD + 100) * BYTES_PER_FRAME);
    CHECK(time == stopped_time + PERIOD_TICKS);
    CHECK(STOP(render_client) == 0);

    CHECK(STOP(loopback_client) == 0);
    CHECK(CAPTURE_GET(loopback, &data, &frames, &flags, 0, 0) == 0);
    CHECK(RESET(loopback_client) == HR(0x8889000b));
    CHECK(CAPTURE_RELEASE(loopback, frames) == 0);
    CHECK(RESET(loopback_client) == 0);
    CHECK(position_of(loopback_clock, 0) == 0);
    expect_empty(loopback);
    CHECK(STOP(capture_client) == 0);
    CHECK(STOP(small_client) == 0);

    CoTaskMemFree(format);
    CHECK(RELEASE(render) == 0);
    CHECK(RELEASE(again) == 1);
    CHECK(RELEASE(clock) == 0);
    CHECK(RELEASE(loopback_clock) == 0);
    CHECK(RELEASE(loopback) == 0);
    CHECK(RELEASE(capture) == 0);
    CHECK(RELEASE(small) == 0);
    CHECK(RELEASE(render_client) == 0);
    CHECK(RELEASE(loopback_client) == 0);
    CHECK(RELEASE(capture_client) == 0);
    CHECK(RELEASE(small_client) == 0);
    CHECK(RELEASE(polled_client) == 0);
    CHECK(RELEASE(wrong_client) == 0);
    CHECK(RELEASE(speakers) == 0);
    CHECK(RELEASE(microphone) == 0);
    CHECK(RELEASE(enumerator) == 0);
    CHECK(CloseHandle(thread) && CloseHandle(semaphore) && CloseHandle(render_event));
    CHECK(CloseHandle(loopback_event) && CloseHandle(capture_event));
    CoUninitialize();
    ExitProcess(0);
}

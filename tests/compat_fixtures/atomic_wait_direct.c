// SPDX-License-Identifier: GPL-3.0-or-later

// Original freestanding Microsoft x64 guest for the STL atomic-wait satellite.
// The five satellite exports forward to the Win32 address waits, so this
// witness mixes both families: a Win32 waiter woken by an STL notify, STL and
// execution waiters woken by the matching wakes, an immediate mismatch, an
// explicit timeout, an unrelated-address control, and a no-scheduler refusal.
// Sequence counts are exact; no wall-clock sleep synchronizes payloads.

typedef unsigned int u32;
typedef unsigned long long u64;
typedef unsigned char u8;

#define IMPORT __declspec(dllimport)
#define CHECK(condition, status) do { if (!(condition)) ExitProcess(status); } while (0)

IMPORT int __stdcall __std_atomic_wait_direct(const void *storage, void *comparand,
                                              u64 size, u32 remaining_timeout);
IMPORT void __stdcall __std_atomic_notify_one_direct(const void *storage);
IMPORT void __stdcall __std_atomic_notify_all_direct(const void *storage);
IMPORT void __stdcall __std_execution_wait_on_uchar(const volatile unsigned char *address,
                                                    unsigned char compare);
IMPORT void __stdcall __std_execution_wake_by_address_all(const volatile void *address);

IMPORT int WaitOnAddress(volatile void *address, const void *compare, u64 width, u32 milliseconds);
IMPORT u64 CreateEventW(void *security, int manual_reset, int initial, const void *name);
IMPORT int SetEvent(u64 event);
IMPORT u64 CreateThread(void *security, u64 stack_size, u32 (*entry)(void *),
                        void *parameter, u32 flags, u32 *thread_id);
IMPORT u32 WaitForSingleObject(u64 handle, u32 milliseconds);
IMPORT int GetExitCodeThread(u64 thread, u32 *status);
IMPORT int CloseHandle(u64 handle);
IMPORT u32 GetLastError(void);
IMPORT void Sleep(u32 milliseconds);
IMPORT __declspec(noreturn) void ExitProcess(u32 status);

static volatile u64 win32_lane;
static volatile u64 stl_lane;
static volatile u64 broadcast_lane;
static volatile u8 byte_lane;
static volatile u64 unrelated_lane;
static volatile u64 unobserved_lane;

struct waiter {
    const void *address;
    u64 expected;
    u32 timeout;
    u64 ready;
    u64 thread;
    volatile u32 completed;
};

static u32 park_on_win32(void *parameter) {
    struct waiter *waiter = parameter;
    if (!SetEvent(waiter->ready))
        return 1;
    const u64 expected = waiter->expected;
    if (!WaitOnAddress((volatile void *)waiter->address, &expected, 8, waiter->timeout))
        return 2;
    if (*(const volatile u64 *)waiter->address != 1)
        return 3;
    waiter->completed = 1;
    return 0;
}

static u32 park_on_stl_direct(void *parameter) {
    struct waiter *waiter = parameter;
    if (!SetEvent(waiter->ready))
        return 1;
    u64 expected = waiter->expected;
    if (!__std_atomic_wait_direct(waiter->address, &expected, 8, waiter->timeout))
        return 2;
    if (*(const volatile u64 *)waiter->address != 1)
        return 3;
    waiter->completed = 1;
    return 0;
}

static u32 park_on_execution_byte(void *parameter) {
    struct waiter *waiter = parameter;
    if (!SetEvent(waiter->ready))
        return 1;
    __std_execution_wait_on_uchar((const volatile unsigned char *)waiter->address, 0);
    if (*(const volatile u8 *)waiter->address != 1)
        return 2;
    waiter->completed = 1;
    return 0;
}

static void start_waiter(struct waiter *waiter, u32 (*entry)(void *), const void *address,
                         u64 expected, u32 timeout) {
    waiter->address = address;
    waiter->expected = expected;
    waiter->timeout = timeout;
    waiter->completed = 0;
    waiter->ready = CreateEventW(0, 0, 0, 0);
    CHECK(waiter->ready != 0, 30);
    waiter->thread = CreateThread(0, 0, entry, waiter, 0, 0);
    CHECK(waiter->thread != 0, 31);
    CHECK(WaitForSingleObject(waiter->ready, 100) == 0, 32);
    // With the main thread asleep the worker runs until it parks.
    Sleep(1);
    CHECK(waiter->completed == 0, 33);
}

static void join_waiter(const struct waiter *waiter) {
    u32 status = 0xffffffffu;
    CHECK(WaitForSingleObject(waiter->thread, 100) == 0, 50);
    CHECK(GetExitCodeThread(waiter->thread, &status) && status == 0, 51);
    CHECK(waiter->completed == 1, 52);
    CHECK(CloseHandle(waiter->thread) && CloseHandle(waiter->ready), 53);
}

void entry(void) {
    const u64 zero = 0;
    const u64 other = 0x80;
    struct waiter win32_waiter;
    struct waiter broadcast_waiters[2];
    struct waiter byte_waiter;
    struct waiter unrelated_waiter;

    // Immediate mismatch on the direct wait does not park.
    CHECK(__std_atomic_wait_direct((const void *)&stl_lane, (void *)&other, 8, 0) != 0, 10);
    // A one-millisecond timeout parks and reports ERROR_TIMEOUT.
    CHECK(!__std_atomic_wait_direct((const void *)&stl_lane, (void *)&zero, 8, 1), 11);
    CHECK(GetLastError() == 1460, 12);
    // The execution wrapper compares its by-value byte and returns at once
    // when the byte differs.
    __std_execution_wait_on_uchar((const volatile unsigned char *)&byte_lane, 1);
    CHECK(byte_lane == 0, 13);

    // A Win32 waiter is woken by an STL notify.
    start_waiter(&win32_waiter, park_on_win32, (const void *)&win32_lane, 0, 100);
    win32_lane = 1;
    __std_atomic_notify_one_direct((const void *)&win32_lane);
    join_waiter(&win32_waiter);

    // An execution-byte waiter is woken by the execution wake.
    start_waiter(&byte_waiter, park_on_execution_byte, (const void *)&byte_lane, 0, 100);
    byte_lane = 1;
    __std_execution_wake_by_address_all((const volatile void *)&byte_lane);
    join_waiter(&byte_waiter);

    // Two STL waiters are woken by one notify-all.
    for (u32 index = 0; index < 2; index += 1)
        start_waiter(&broadcast_waiters[index], park_on_stl_direct, (const void *)&broadcast_lane, 0, 100);
    broadcast_lane = 1;
    __std_atomic_notify_all_direct((const void *)&broadcast_lane);
    join_waiter(&broadcast_waiters[0]);
    join_waiter(&broadcast_waiters[1]);

    // Waking an unrelated address leaves the parked waiter asleep; the
    // matching notify then completes it.
    start_waiter(&unrelated_waiter, park_on_stl_direct, (const void *)&unrelated_lane, 0, 100);
    unobserved_lane = 1;
    __std_atomic_notify_one_direct((const void *)&unobserved_lane);
    Sleep(1);
    CHECK(unrelated_waiter.completed == 0, 60);
    unrelated_lane = 1;
    __std_atomic_notify_all_direct((const void *)&unrelated_lane);
    join_waiter(&unrelated_waiter);

    ExitProcess(0);
}

void unscheduled_entry(void) {
    const u64 zero = 0;
    CHECK(!__std_atomic_wait_direct((const void *)&stl_lane, (void *)&zero, 8, 100), 70);
    CHECK(GetLastError() == 50, 71);
    __std_execution_wait_on_uchar((const volatile unsigned char *)&byte_lane, 0);
    CHECK(GetLastError() == 50, 72);
    ExitProcess(0);
}

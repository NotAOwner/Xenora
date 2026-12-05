// SPDX-License-Identifier: GPL-3.0-or-later

// Original AMD64 Windows guest. A failed check exits with its source line.
// It exercises the Unicode USER32 window model: the C++ `this`-during-create
// pattern, per-window private data, geometry and monitor queries, synchronous
// same-thread SendMessage, a blocking GetMessage loop with two timers, and the
// documented negative cases.
typedef unsigned int u32;
typedef unsigned short u16;
typedef unsigned long long u64;
typedef unsigned long long uptr;
typedef long long iptr;
typedef void *handle;

typedef iptr (*window_proc)(handle, u32, uptr, iptr);
typedef void (*timer_proc)(handle, u32, uptr, u32);

struct window_class_ex {
    u32 size, style;
    window_proc proc;
    int class_extra, window_extra;
    handle instance, icon, cursor, background;
    const u16 *menu_name, *class_name;
    handle small_icon;
};

struct create_struct {
    void *params;
    handle instance, menu, parent;
    int height, width, y, x, style;
    const u16 *title, *class_name;
    u32 exstyle;
};

struct rect {
    int left, top, right, bottom;
};

struct monitor_info {
    u32 size;
    struct rect monitor, work;
    u32 flags;
};

struct message {
    handle window;
    u32 id;
    uptr wparam;
    iptr lparam;
    u32 time;
    int x, y;
    u32 private_data;
};

_Static_assert(sizeof(struct window_class_ex) == 80, "AMD64 WNDCLASSEXW");
_Static_assert(sizeof(struct create_struct) == 80, "AMD64 CREATESTRUCTW");
_Static_assert(sizeof(struct rect) == 16, "AMD64 RECT");
_Static_assert(sizeof(struct monitor_info) == 40, "AMD64 MONITORINFO");
_Static_assert(sizeof(struct message) == 48, "AMD64 MSG");

#define IMPORT __declspec(dllimport)
IMPORT u16 RegisterClassExW(const struct window_class_ex *);
IMPORT int UnregisterClassW(const u16 *, handle);
IMPORT handle CreateWindowExW(u32, const u16 *, const u16 *, u32, int, int, int, int,
                             handle, handle, handle, void *);
IMPORT iptr DefWindowProcW(handle, u32, uptr, iptr);
IMPORT int GetMessageW(struct message *, handle, u32, u32);
IMPORT int GetMessageA(struct message *, handle, u32, u32);
IMPORT int PeekMessageW(struct message *, handle, u32, u32, u32);
IMPORT int TranslateMessage(const struct message *);
IMPORT iptr DispatchMessageW(const struct message *);
IMPORT iptr SendMessageW(handle, u32, uptr, iptr);
IMPORT void PostQuitMessage(int);
IMPORT iptr SetWindowLongPtrW(handle, int, iptr);
IMPORT iptr GetWindowLongPtrW(handle, int);
IMPORT int SetWindowLongW(handle, int, int);
IMPORT int GetWindowLongW(handle, int);
IMPORT int GetClientRect(handle, struct rect *);
IMPORT int GetWindowRect(handle, struct rect *);
IMPORT int AdjustWindowRect(struct rect *, u32, int);
IMPORT int AdjustWindowRectEx(struct rect *, u32, int, u32);
IMPORT int MoveWindow(handle, int, int, int, int, int);
IMPORT int SetWindowPos(handle, handle, int, int, int, int, u32);
IMPORT int GetSystemMetrics(int);
IMPORT u32 GetDpiForWindow(handle);
IMPORT handle MonitorFromWindow(handle, u32);
IMPORT int GetMonitorInfoW(handle, struct monitor_info *);
IMPORT uptr SetTimer(handle, uptr, u32, timer_proc);
IMPORT int KillTimer(handle, uptr);
IMPORT int DestroyWindow(handle);
IMPORT int ShowWindow(handle, int);
IMPORT int IsWindowVisible(handle);
IMPORT handle CreateThread(void *, uptr, u32 (*)(void *), void *, u32, u32 *);
IMPORT handle CreateEventW(void *, int, int, const u16 *);
IMPORT int SetEvent(handle);
IMPORT u32 WaitForSingleObject(handle, u32);
IMPORT int CloseHandle(handle);
IMPORT u32 GetLastError(void);
IMPORT void SetLastError(u32);
IMPORT void Sleep(u32);
IMPORT __declspec(noreturn) void ExitProcess(u32);

#define CHECK(condition) do { if (!(condition)) ExitProcess(__LINE__); } while (0)
#define LOWORD(value) ((u32)(value) & 0xffffu)
#define HIWORD(value) (((u32)(value) >> 16) & 0xffffu)
#define MAKELPARAM(low, high) \
    ((iptr)(((u32)(low) & 0xffffu) | (((u32)(high) & 0xffffu) << 16)))

#define WS_OVERLAPPEDWINDOW 0x00cf0000u
#define GWL_STYLE (-16)
#define GWLP_WNDPROC (-4)
#define GWLP_USERDATA (-21)
#define WM_CREATE 0x0001u
#define WM_MOVE 0x0003u
#define WM_SIZE 0x0005u
#define WM_QUIT 0x0012u
#define WM_NCCREATE 0x0081u
#define WM_NCDESTROY 0x0082u
#define WM_TIMER 0x0113u
#define PAYLOAD_MESSAGE 0x8001u
#define PM_REMOVE 1u
#define SWP_NOSIZE 0x0001u
#define SWP_NOMOVE 0x0002u
#define SWP_NOZORDER 0x0004u
#define SIZE_RESTORED 0u
#define ERROR_INVALID_PARAMETER 87u
#define ERROR_NOT_SUPPORTED 50u
#define ERROR_INVALID_WINDOW_HANDLE 1400u
#define ERROR_NOACCESS 998u
#define ERROR_CLASS_ALREADY_EXISTS 1410u
#define ERROR_CLASS_DOES_NOT_EXIST 1411u
#define ERROR_CLASS_HAS_WINDOWS 1412u
#define INFINITE 0xffffffffu
#define MONITOR_DEFAULTTONULL 0u
#define PAYLOAD_WPARAM 0x1234u
#define PAYLOAD_LPARAM 0x5678ll
#define SUBCLASS_RESULT 0x55aa

extern char __ImageBase;
static const u16 class_name[] = {
    'X', 'e', 'n', 'o', 'r', 'a', 'U', 'n', 'i', 'c', 'o', 'd', 'e',
    'S', 't', 'a', 't', 'e', 0};
static const u16 title[] = {
    'X', 'e', 'n', 'o', 'r', 'a', ' ', 'u', 'n', 'i', 'c', 'o', 'd', 'e', 0};
static const u16 bad_surrogate[] = {0xd800, 0};

struct app_state {
    u64 magic;
    u32 window_ticks;
    u32 proc_ticks;
    u32 move_count;
    u32 size_count;
};

static struct app_state app = {
    .magic = 0x0000000012345678ull,
};
static handle main_window, callback_window, worker_window;
static handle ready_event, done_event;
static u32 last_phase;
static u16 class_atom;
static int relaxed_creation;
static int subclass_calls;

static int same_text(const u16 *left, const u16 *right) {
    while (*left && *left == *right) {
        ++left;
        ++right;
    }
    return *left == *right;
}

static iptr on_message(handle window, u32 message, uptr wparam, iptr lparam) {
    switch (message) {
    case WM_NCCREATE: {
        const struct create_struct *create = (const struct create_struct *)lparam;
        CHECK(create && wparam == 0 && window);
        CHECK(create->params == &app);
        CHECK(create->instance == &__ImageBase);
        CHECK(!create->menu && !create->parent && !create->exstyle);
        CHECK(create->style == WS_OVERLAPPEDWINDOW);
        CHECK(same_text(create->title, title));
        if (relaxed_creation) {
            CHECK(create->x == 0 && create->y == 0);
            CHECK(create->width == 200 && create->height == 100);
            CHECK((uptr)create->class_name == class_atom);
        } else {
            CHECK(create->x == 100 && create->y == 80);
            CHECK(create->width == 800 && create->height == 600);
            CHECK(same_text(create->class_name, class_name));
        }
        // The C++ pattern: publish `this` during creation.
        CHECK(SetWindowLongPtrW(window, GWLP_USERDATA, (iptr)create->params) == 0);
        callback_window = window;
        last_phase = WM_NCCREATE;
        return DefWindowProcW(window, message, wparam, lparam);
    }
    case WM_CREATE:
        CHECK(last_phase == WM_NCCREATE && callback_window == window);
        CHECK(GetWindowLongPtrW(window, GWLP_USERDATA) == (iptr)&app);
        last_phase = WM_CREATE;
        return 0;
    case WM_MOVE:
        if (window == main_window) {
            struct rect current;
            CHECK(GetWindowRect(window, &current));
            CHECK(current.left == (int)(short)LOWORD(lparam));
            CHECK(current.top == (int)(short)HIWORD(lparam));
            ++app.move_count;
        }
        return 0;
    case WM_SIZE:
        if (window == main_window) {
            struct rect client;
            CHECK(wparam == SIZE_RESTORED);
            CHECK(GetClientRect(window, &client));
            CHECK(client.right == (int)LOWORD(lparam));
            CHECK(client.bottom == (int)HIWORD(lparam));
            ++app.size_count;
        }
        return 0;
    case PAYLOAD_MESSAGE: {
        struct app_state *state =
            (struct app_state *)GetWindowLongPtrW(window, GWLP_USERDATA);
        CHECK(state == &app);
        CHECK(wparam == PAYLOAD_WPARAM && lparam == PAYLOAD_LPARAM);
        return (iptr)(state->magic + PAYLOAD_WPARAM + (uptr)PAYLOAD_LPARAM);
    }
    case WM_TIMER:
        if (window == main_window && wparam == 1)
            ++app.window_ticks;
        return 0;
    case 0x0002u: // WM_DESTROY
        last_phase = 0x0002u;
        return 0;
    case WM_NCDESTROY:
        last_phase = WM_NCDESTROY;
        return DefWindowProcW(window, message, wparam, lparam);
    default:
        return DefWindowProcW(window, message, wparam, lparam);
    }
}

static iptr subclass_proc(handle window, u32 message, uptr wparam, iptr lparam) {
    (void)window;
    (void)wparam;
    (void)lparam;
    CHECK(message == PAYLOAD_MESSAGE);
    ++subclass_calls;
    return SUBCLASS_RESULT;
}

static void on_timer(handle window, u32 message, uptr id, u32 time) {
    (void)time;
    CHECK(window == main_window && message == WM_TIMER && id == 2);
    ++app.proc_ticks;
}

static int rect_is(const struct rect *rect, int left, int top, int right, int bottom) {
    return rect->left == left && rect->top == top && rect->right == right &&
           rect->bottom == bottom;
}

static handle create_window(void) {
    last_phase = 0;
    callback_window = 0;
    return CreateWindowExW(0, class_name, title, WS_OVERLAPPEDWINDOW, 100, 80, 800, 600,
                           0, 0, &__ImageBase, &app);
}

static u32 worker(void *parameter) {
    (void)parameter;
    handle window = create_window();
    CHECK(window && window == callback_window && last_phase == WM_CREATE);
    worker_window = window;
    CHECK(SetEvent(ready_event));
    CHECK(WaitForSingleObject(done_event, INFINITE) == 0);
    CHECK(DestroyWindow(window) && last_phase == WM_NCDESTROY);
    return 0;
}

static void check_geometry(handle window) {
    struct rect client, frame;
    CHECK(GetClientRect(window, &client));
    CHECK(rect_is(&client, 0, 0, 792, 572));
    CHECK(GetWindowRect(window, &frame));
    CHECK(rect_is(&frame, 100, 80, 900, 680));

    frame.left = 0;
    frame.top = 0;
    frame.right = 640;
    frame.bottom = 480;
    CHECK(AdjustWindowRectEx(&frame, WS_OVERLAPPEDWINDOW, 0, 0));
    CHECK(rect_is(&frame, -4, -24, 644, 484));
    frame.left = 10;
    frame.top = 20;
    frame.right = 110;
    frame.bottom = 220;
    CHECK(AdjustWindowRect(&frame, 0, 0));
    CHECK(rect_is(&frame, 10, 20, 110, 220));
    CHECK(!AdjustWindowRectEx(&frame, 0, 1, 0) &&
          GetLastError() == ERROR_NOT_SUPPORTED);

    CHECK(GetSystemMetrics(0) == 1920);
    CHECK(GetSystemMetrics(1) == 1080);
    CHECK(GetSystemMetrics(78) == 1920);
    CHECK(GetSystemMetrics(79) == 1080);
    CHECK(GetDpiForWindow(window) == 96u);

    handle monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONULL);
    CHECK(monitor);
    struct monitor_info info;
    info.size = sizeof(info);
    CHECK(GetMonitorInfoW(monitor, &info));
    CHECK(info.size == sizeof(info) && info.flags == 1u);
    CHECK(rect_is(&info.monitor, 0, 0, 1920, 1080));
    CHECK(rect_is(&info.work, 0, 0, 1920, 1080));
    info.size = 39;
    CHECK(!GetMonitorInfoW(monitor, &info) &&
          GetLastError() == ERROR_INVALID_PARAMETER);

    app.move_count = 0;
    app.size_count = 0;
    CHECK(MoveWindow(window, 20, 40, 1280, 720, 1));
    CHECK(app.move_count == 1 && app.size_count == 1);
    CHECK(GetClientRect(window, &client));
    CHECK(rect_is(&client, 0, 0, 1272, 692));
    CHECK(GetWindowRect(window, &frame));
    CHECK(rect_is(&frame, 20, 40, 1300, 760));

    CHECK(SetWindowPos(window, 0, 50, 60, 1024, 768, SWP_NOZORDER));
    CHECK(app.move_count == 2 && app.size_count == 2);
    CHECK(GetClientRect(window, &client));
    CHECK(rect_is(&client, 0, 0, 1016, 740));
    CHECK(GetWindowRect(window, &frame));
    CHECK(rect_is(&frame, 50, 60, 1074, 828));

    CHECK(SetWindowPos(window, 0, 0, 0, 0, 0,
                       SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER));
    CHECK(app.move_count == 2 && app.size_count == 2);
}

static void check_window_long(handle window) {
    CHECK(GetWindowLongPtrW(window, GWLP_USERDATA) == (iptr)&app);
    CHECK(GetWindowLongW(window, GWL_STYLE) == (int)WS_OVERLAPPEDWINDOW);
    CHECK(SetWindowLongW(window, GWL_STYLE, (int)WS_OVERLAPPEDWINDOW) ==
          (int)WS_OVERLAPPEDWINDOW);
    SetLastError(0);
    CHECK(SetWindowLongW(window, GWL_STYLE, 1) == 0 &&
          GetLastError() == ERROR_NOT_SUPPORTED);

    // cbWndExtra is 24 bytes: aligned eight-byte and four-byte accesses.
    CHECK(SetWindowLongPtrW(window, 0, (iptr)0x1122334455667788ull) == 0);
    CHECK(GetWindowLongPtrW(window, 0) == (iptr)0x1122334455667788ull);
    CHECK(SetWindowLongPtrW(window, 16, (iptr)0xaabbccddeeff0011ull) == 0);
    CHECK(GetWindowLongPtrW(window, 16) == (iptr)0xaabbccddeeff0011ull);
    CHECK(SetWindowLongW(window, 8, (int)0xdeadbeef) == 0);
    CHECK(GetWindowLongW(window, 8) == (int)0xdeadbeef);
    SetLastError(0);
    CHECK(SetWindowLongPtrW(window, 4, 0) == 0 &&
          GetLastError() == ERROR_INVALID_PARAMETER);
    SetLastError(0);
    CHECK(SetWindowLongPtrW(window, 24, 0) == 0 &&
          GetLastError() == ERROR_INVALID_PARAMETER);
    SetLastError(0);
    CHECK(GetWindowLongPtrW(window, 24) == 0 &&
          GetLastError() == ERROR_INVALID_PARAMETER);

    // A data pointer is not executable and may not become a window procedure.
    CHECK(GetWindowLongPtrW(window, GWLP_WNDPROC) == (iptr)on_message);
    SetLastError(0);
    CHECK(SetWindowLongPtrW(window, GWLP_WNDPROC, (iptr)&app) == 0 &&
          GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(SetWindowLongPtrW(window, GWLP_WNDPROC, (iptr)subclass_proc) ==
          (iptr)on_message);
    CHECK(SendMessageW(window, PAYLOAD_MESSAGE, PAYLOAD_WPARAM,
                       PAYLOAD_LPARAM) == SUBCLASS_RESULT);
    CHECK(subclass_calls == 1);
    CHECK(SetWindowLongPtrW(window, GWLP_WNDPROC, (iptr)on_message) ==
          (iptr)subclass_proc);
    CHECK(SendMessageW(window, PAYLOAD_MESSAGE, PAYLOAD_WPARAM, PAYLOAD_LPARAM) ==
          (iptr)(app.magic + PAYLOAD_WPARAM + (uptr)PAYLOAD_LPARAM));
    CHECK(subclass_calls == 1);
}

static void check_negative(void) {
    struct rect rect;
    struct message message;
    handle missing = (handle)0x1234;

    SetLastError(0);
    CHECK(!GetClientRect(missing, &rect) &&
          GetLastError() == ERROR_INVALID_WINDOW_HANDLE);
    SetLastError(0);
    CHECK(GetWindowLongPtrW(missing, GWLP_USERDATA) == 0 &&
          GetLastError() == ERROR_INVALID_WINDOW_HANDLE);
    SetLastError(0);
    CHECK(SendMessageW(missing, PAYLOAD_MESSAGE, 0, 0) == 0 &&
          GetLastError() == ERROR_INVALID_WINDOW_HANDLE);
    SetLastError(0);
    CHECK(!DestroyWindow(missing) &&
          GetLastError() == ERROR_INVALID_WINDOW_HANDLE);

    SetLastError(0);
    CHECK(GetMessageW(0, 0, 0, 0) == -1 && GetLastError() == ERROR_NOACCESS);
    SetLastError(0);
    CHECK(GetMessageA(0, 0, 0, 0) == -1 && GetLastError() == ERROR_NOACCESS);
    SetLastError(0);
    CHECK(GetMessageW(&message, missing, 0, 0) == -1 &&
          GetLastError() == ERROR_INVALID_WINDOW_HANDLE);

    // A null RECT is a documented access failure, not an empty result.
    SetLastError(0);
    CHECK(!GetClientRect(main_window, 0) && GetLastError() == ERROR_NOACCESS);
    SetLastError(0);
    CHECK(!GetWindowRect(main_window, 0) && GetLastError() == ERROR_NOACCESS);

    SetLastError(0);
    CHECK(!CreateWindowExW(0, 0, title, WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, 0, 0,
                           &__ImageBase, &app) &&
          GetLastError() == ERROR_INVALID_PARAMETER);
}

static void check_quit_message(void) {
    struct message message;
    SetLastError(0);
    PostQuitMessage(7);
    CHECK(GetMessageW(&message, 0, 0, 0) == 0);
    CHECK(message.window == 0 && message.id == WM_QUIT && message.wparam == 7);
    CHECK(!PeekMessageW(&message, 0, 0, 0, PM_REMOVE));
    PostQuitMessage(9);
    CHECK(GetMessageA(&message, 0, 0, 0) == 0);
    CHECK(message.window == 0 && message.id == WM_QUIT && message.wparam == 9);
}

static void check_timer_peek(handle window) {
    struct message message;
    CHECK(SetTimer(window, 9, 10, 0) == 9);
    Sleep(25);
    CHECK(PeekMessageW(&message, window, WM_TIMER, WM_TIMER, PM_REMOVE));
    CHECK(message.window == window && message.id == WM_TIMER &&
          message.wparam == 9 && message.lparam == 0);
    CHECK(KillTimer(window, 9));
    CHECK(!PeekMessageW(&message, window, WM_TIMER, WM_TIMER, PM_REMOVE));
}

static void check_timer_loop(handle window) {
    struct message message;
    CHECK(SetTimer(window, 1, 10, 0) == 1);
    CHECK(SetTimer(window, 2, 10, on_timer) == 2);
    for (;;) {
        int result = GetMessageW(&message, 0, 0, 0);
        if (result == 0)
            break;
        CHECK(result == 1);
        CHECK(TranslateMessage(&message) == 0);
        DispatchMessageW(&message);
        if (app.window_ticks >= 2 && app.proc_ticks >= 2) {
            CHECK(KillTimer(window, 1));
            CHECK(KillTimer(window, 2));
            SetLastError(0);
            CHECK(!KillTimer(window, 1) &&
                  GetLastError() == ERROR_INVALID_PARAMETER);
            PostQuitMessage(42);
        }
    }
    CHECK(app.window_ticks >= 2 && app.proc_ticks >= 2);
    CHECK(message.id == WM_QUIT && message.wparam == 42);
}

static void check_cross_thread(handle window) {
    (void)window;
    ready_event = CreateEventW(0, 1, 0, 0);
    done_event = CreateEventW(0, 1, 0, 0);
    CHECK(ready_event && done_event);
    handle thread = CreateThread(0, 0, worker, 0, 0, 0);
    CHECK(thread);
    CHECK(WaitForSingleObject(ready_event, INFINITE) == 0);
    CHECK(worker_window != 0);
    SetLastError(0);
    CHECK(SendMessageW(worker_window, PAYLOAD_MESSAGE, PAYLOAD_WPARAM,
                       PAYLOAD_LPARAM) == 0);
    CHECK(GetLastError() == ERROR_NOT_SUPPORTED);
    CHECK(SetEvent(done_event));
    CHECK(WaitForSingleObject(thread, INFINITE) == 0);
    CHECK(CloseHandle(thread) && CloseHandle(ready_event) && CloseHandle(done_event));
    struct rect rect;
    SetLastError(0);
    CHECK(!GetClientRect(worker_window, &rect) &&
          GetLastError() == ERROR_INVALID_WINDOW_HANDLE);
}

void entry(void) {
    struct window_class_ex specification = {
        .size = sizeof(struct window_class_ex),
        .proc = on_message,
        .window_extra = 24,
        .instance = &__ImageBase,
        .class_name = class_name,
    };
    class_atom = RegisterClassExW(&specification);
    CHECK(class_atom);
    SetLastError(0);
    CHECK(!RegisterClassExW(&specification) &&
          GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
    struct window_class_ex invalid = specification;
    invalid.class_name = bad_surrogate;
    SetLastError(0);
    CHECK(!RegisterClassExW(&invalid) &&
          GetLastError() == ERROR_INVALID_PARAMETER);

    main_window = create_window();
    CHECK(main_window && main_window == callback_window && last_phase == WM_CREATE);
    check_geometry(main_window);
    check_window_long(main_window);
    CHECK(SendMessageW(main_window, PAYLOAD_MESSAGE, PAYLOAD_WPARAM,
                       PAYLOAD_LPARAM) ==
          (iptr)(app.magic + PAYLOAD_WPARAM + (uptr)PAYLOAD_LPARAM));

    // A class atom is a valid `lpszClassName` for creation.
    relaxed_creation = 1;
    handle atom_window = CreateWindowExW(0, (const u16 *)(uptr)class_atom, title,
                                         WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, 0, 0,
                                         &__ImageBase, &app);
    relaxed_creation = 0;
    CHECK(atom_window && atom_window == callback_window && last_phase == WM_CREATE);
    CHECK(DestroyWindow(atom_window) && last_phase == WM_NCDESTROY);

    SetLastError(0);
    CHECK(!UnregisterClassW(class_name, &__ImageBase) &&
          GetLastError() == ERROR_CLASS_HAS_WINDOWS);

    check_negative();
    check_quit_message();
    check_timer_peek(main_window);
    check_timer_loop(main_window);
    check_cross_thread(main_window);

    CHECK(!ShowWindow(main_window, 0) && !IsWindowVisible(main_window));
    CHECK(DestroyWindow(main_window) && last_phase == WM_NCDESTROY);
    CHECK(!DestroyWindow(main_window));
    CHECK(UnregisterClassW(class_name, &__ImageBase));
    SetLastError(0);
    CHECK(!UnregisterClassW(class_name, &__ImageBase) &&
          GetLastError() == ERROR_CLASS_DOES_NOT_EXIST);
    ExitProcess(0);
}

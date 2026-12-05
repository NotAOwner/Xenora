// SPDX-License-Identifier: GPL-3.0-or-later
//
// Original freestanding GameInput v0 ABI witness. It uses only the public
// microsoftconnect/GameInput v0 interface shape and returns distinct failure
// statuses for independently checkable contract violations.

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef int i32;
typedef unsigned long long u64;
typedef long long i64;

#define IMPORT __declspec(dllimport)

typedef struct IGameInput IGameInput;
typedef struct IGameInputReading IGameInputReading;
typedef struct IGameInputDevice IGameInputDevice;
typedef struct IGameInputDispatcher IGameInputDispatcher;

typedef struct {
    u32 buttons;
    float leftTrigger;
    float rightTrigger;
    float leftThumbstickX;
    float leftThumbstickY;
    float rightThumbstickX;
    float rightThumbstickY;
} GameInputGamepadState;

typedef struct {
    u32 scanCode;
    u32 codePoint;
    u8 virtualKey;
    u8 isDeadKey;
} GameInputKeyState;

typedef struct {
    u32 buttons;
    u32 pad;
    i64 positionX;
    i64 positionY;
    i64 wheelX;
    i64 wheelY;
} GameInputMouseState;

typedef void (*GameInputReadingCallback)(u64 token, void *context, IGameInputReading *reading, u32 overrun);
typedef void (*GameInputDeviceCallback)(u64 token, void *context, IGameInputDevice *device, u64 timestamp, u32 current, u32 previous);

typedef struct {
    u32 (***unused)(void);
} ComPadding;

typedef struct IGameInputReadingVtbl IGameInputReadingVtbl;
struct IGameInputReading {
    IGameInputReadingVtbl *lpVtbl;
};
struct IGameInputReadingVtbl {
    u32 (*QueryInterface)(IGameInputReading *, const u8 *, void **);
    u32 (*AddRef)(IGameInputReading *);
    u32 (*Release)(IGameInputReading *);
    u32 (*GetInputKind)(IGameInputReading *);
    u64 (*GetSequenceNumber)(IGameInputReading *, u32);
    u64 (*GetTimestamp)(IGameInputReading *);
    void (*GetDevice)(IGameInputReading *, IGameInputDevice **);
    u32 (*GetRawReport)(IGameInputReading *, void **);
    u32 (*GetControllerAxisCount)(IGameInputReading *);
    u32 (*GetControllerAxisState)(IGameInputReading *, u32, float *);
    u32 (*GetControllerButtonCount)(IGameInputReading *);
    u32 (*GetControllerButtonState)(IGameInputReading *, u32, u8 *);
    u32 (*GetControllerSwitchCount)(IGameInputReading *);
    u32 (*GetControllerSwitchState)(IGameInputReading *, u32, u32 *);
    u32 (*GetKeyCount)(IGameInputReading *);
    u32 (*GetKeyState)(IGameInputReading *, u32, GameInputKeyState *);
    u32 (*GetMouseState)(IGameInputReading *, GameInputMouseState *);
    u32 (*GetTouchCount)(IGameInputReading *);
    u32 (*GetTouchState)(IGameInputReading *, u32, void *);
    u32 (*GetMotionState)(IGameInputReading *, void *);
    u32 (*GetArcadeStickState)(IGameInputReading *, void *);
    u32 (*GetFlightStickState)(IGameInputReading *, void *);
    u32 (*GetGamepadState)(IGameInputReading *, GameInputGamepadState *);
    u32 (*GetRacingWheelState)(IGameInputReading *, void *);
    u32 (*GetUiNavigationState)(IGameInputReading *, void *);
};

typedef struct IGameInputDeviceVtbl IGameInputDeviceVtbl;
struct IGameInputDevice {
    IGameInputDeviceVtbl *lpVtbl;
};
struct IGameInputDeviceVtbl {
    u32 (*QueryInterface)(IGameInputDevice *, const u8 *, void **);
    u32 (*AddRef)(IGameInputDevice *);
    u32 (*Release)(IGameInputDevice *);
    const void *(*GetDeviceInfo)(IGameInputDevice *);
    u32 (*GetDeviceStatus)(IGameInputDevice *);
    void (*GetBatteryState)(IGameInputDevice *, void *);
    u32 (*CreateForceFeedbackEffect)(IGameInputDevice *, u32, const void *, void **);
    u32 (*IsForceFeedbackMotorPoweredOn)(IGameInputDevice *, u32);
    void (*SetForceFeedbackMotorGain)(IGameInputDevice *, u32, float);
    u32 (*SetHapticMotorState)(IGameInputDevice *, u32, const void *);
    void (*SetRumbleState)(IGameInputDevice *, const void *);
    void (*SetInputSynchronizationState)(IGameInputDevice *, u32);
    void (*SendInputSynchronizationHint)(IGameInputDevice *);
    void (*PowerOff)(IGameInputDevice *);
    u32 (*CreateRawDeviceReport)(IGameInputDevice *, u32, u32, void **);
    u32 (*GetRawDeviceFeature)(IGameInputDevice *, u32, void **);
    u32 (*SetRawDeviceFeature)(IGameInputDevice *, void *);
    u32 (*SendRawDeviceOutput)(IGameInputDevice *, void *);
    u32 (*SendRawDeviceOutputWithResponse)(IGameInputDevice *, void *, void **);
    u32 (*ExecuteRawDeviceIoControl)(IGameInputDevice *, u32, u64, const void *, u64, void *, u64 *);
    u32 (*AcquireExclusiveRawDeviceAccess)(IGameInputDevice *, u64);
    void (*ReleaseExclusiveRawDeviceAccess)(IGameInputDevice *);
};

typedef struct IGameInputDispatcherVtbl IGameInputDispatcherVtbl;
struct IGameInputDispatcher {
    IGameInputDispatcherVtbl *lpVtbl;
};
struct IGameInputDispatcherVtbl {
    u32 (*QueryInterface)(IGameInputDispatcher *, const u8 *, void **);
    u32 (*AddRef)(IGameInputDispatcher *);
    u32 (*Release)(IGameInputDispatcher *);
    u32 (*Dispatch)(IGameInputDispatcher *, u64);
    u32 (*OpenWaitHandle)(IGameInputDispatcher *, void **);
};

typedef struct IGameInputVtbl IGameInputVtbl;
struct IGameInput {
    IGameInputVtbl *lpVtbl;
};
struct IGameInputVtbl {
    u32 (*QueryInterface)(IGameInput *, const u8 *, void **);
    u32 (*AddRef)(IGameInput *);
    u32 (*Release)(IGameInput *);
    u64 (*GetCurrentTimestamp)(IGameInput *);
    u32 (*GetCurrentReading)(IGameInput *, u32, IGameInputDevice *, IGameInputReading **);
    u32 (*GetNextReading)(IGameInput *, IGameInputReading *, u32, IGameInputDevice *, IGameInputReading **);
    u32 (*GetPreviousReading)(IGameInput *, IGameInputReading *, u32, IGameInputDevice *, IGameInputReading **);
    u32 (*GetTemporalReading)(IGameInput *, u64, IGameInputDevice *, IGameInputReading **);
    u32 (*RegisterReadingCallback)(IGameInput *, IGameInputDevice *, u32, float, void *, GameInputReadingCallback, u64 *);
    u32 (*RegisterDeviceCallback)(IGameInput *, IGameInputDevice *, u32, u32, u32, void *, GameInputDeviceCallback, u64 *);
    u32 (*RegisterGuideButtonCallback)(IGameInput *, IGameInputDevice *, void *, void *, u64 *);
    u32 (*RegisterKeyboardLayoutCallback)(IGameInput *, IGameInputDevice *, void *, void *, u64 *);
    void (*StopCallback)(IGameInput *, u64);
    u32 (*UnregisterCallback)(IGameInput *, u64, u64);
    u32 (*CreateDispatcher)(IGameInput *, IGameInputDispatcher **);
    u32 (*CreateAggregateDevice)(IGameInput *, u32, IGameInputDevice **);
    u32 (*FindDeviceFromId)(IGameInput *, const void *, IGameInputDevice **);
    u32 (*FindDeviceFromObject)(IGameInput *, void *, IGameInputDevice **);
    u32 (*FindDeviceFromPlatformHandle)(IGameInput *, u64, IGameInputDevice **);
    u32 (*FindDeviceFromPlatformString)(IGameInput *, const void *, IGameInputDevice **);
    u32 (*EnableOemDeviceSupport)(IGameInput *, u16, u16, u8, u8);
    void (*SetFocusPolicy)(IGameInput *, u32);
};

IMPORT u32 GameInputCreate(IGameInput **out);
IMPORT u32 XenoraGameInputFixturePublish(u32 which);
IMPORT __declspec(noreturn) void ExitProcess(u32 status);

/* MSVC floating-point codegen references this freestanding link symbol. */
int _fltused;

#define KIND_KEYBOARD 0x10u
#define KIND_MOUSE 0x20u
#define KIND_GAMEPAD 0x40000u
#define KIND_ALL 0x40030u
#define STATUS_ANY 0x00ffffffu
#define BLOCKING_ENUMERATION 2u

static const u8 IID_INPUT[16] = {0x7e,0x2a,0xbe,0x11,0x54,0x42,0x5a,0x44,0x9c,0x09,0xff,0xc4,0x0f,0x00,0x69,0x18};
static const u8 IID_UNKNOWN_INTERFACE[16] = {1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16};

static volatile u32 reading_calls;
static volatile u32 device_calls;
static volatile u32 reading_bad;
static volatile u32 device_bad;
static volatile u64 reading_sequence;
static volatile u64 device_token_seen;
static volatile u32 reading_button_seen;
static volatile u64 expected_reading_token;
static volatile u64 expected_device_token;

static u32 read32(const void *base, u32 offset) {
    const u8 *p = (const u8 *)base + offset;
    return (u32)p[0] | ((u32)p[1] << 8) | ((u32)p[2] << 16) | ((u32)p[3] << 24);
}

static u16 read16(const void *base, u32 offset) {
    const u8 *p = (const u8 *)base + offset;
    return (u16)(p[0] | ((u16)p[1] << 8));
}

static void reading_callback(u64 token, void *context, IGameInputReading *reading, u32 overrun) {
    GameInputGamepadState state;
    reading_calls++;
    if (token != expected_reading_token || context != (void *)0x1234567890abcdefULL || reading == 0 || overrun != 0) {
        reading_bad++;
        return;
    }
    if (!reading->lpVtbl->GetGamepadState(reading, &state)) {
        reading_bad++;
        return;
    }
    reading_sequence = reading->lpVtbl->GetSequenceNumber(reading, KIND_GAMEPAD);
    reading_button_seen = state.buttons;
}

static void device_callback(u64 token, void *context, IGameInputDevice *device, u64 timestamp, u32 current, u32 previous) {
    const void *info;
    device_calls++;
    device_token_seen = token;
    if (token != expected_device_token || context != (void *)0xfedcba0987654321ULL || device == 0 || timestamp == 0 || current != 7 || previous != 0) {
        device_bad++;
        return;
    }
    info = device->lpVtbl->GetDeviceInfo(device);
    if (info == 0 || read32(info, 0) != 0x140 || (read32(info, 104) & KIND_GAMEPAD) == 0) {
        device_bad++;
    }
}

static void fail(u32 status) {
    ExitProcess(status);
}

static void need(u32 condition, u32 status) {
    if (!condition) {
        fail(status);
    }
}

void entry(void) {
    IGameInput *input = 0;
    IGameInputReading *reading = 0;
    IGameInputReading *reading_again = 0;
    IGameInputReading *previous = 0;
    IGameInputReading *next = 0;
    IGameInputReading *temporal = 0;
    IGameInputDevice *device = 0;
    IGameInputDevice *found = 0;
    IGameInputDevice *found_object = 0;
    IGameInputDispatcher *dispatcher = 0;
    GameInputGamepadState pad;
    GameInputKeyState keys[2];
    GameInputMouseState mouse;
    const void *info;
    u64 read_token = 0;
    u64 device_token = 0;
    void *unknown = 0;

    need(GameInputCreate(0) == 0x80004003, 2);
    need(GameInputCreate(&input) == 0 && input != 0, 3);
    need(input->lpVtbl->QueryInterface(input, IID_INPUT, (void **)&unknown) == 0 && unknown == input, 4);
    need(input->lpVtbl->QueryInterface(input, IID_UNKNOWN_INTERFACE, (void **)&unknown) == 0x80004002, 5);

    need(input->lpVtbl->GetCurrentReading(input, KIND_GAMEPAD, 0, &reading) == 0 && reading != 0, 6);
    need((reading->lpVtbl->GetInputKind(reading) & KIND_GAMEPAD) != 0, 7);
    need(input->lpVtbl->GetCurrentReading(input, KIND_GAMEPAD, 0, &reading_again) == 0 && reading_again == reading, 49);
    reading_again->lpVtbl->Release(reading_again);
    need(reading->lpVtbl->GetGamepadState(reading, &pad) != 0, 8);
    need((pad.buttons & 0x4) != 0 && (pad.buttons & 0x40) != 0, 9);
    need(pad.leftTrigger == 1.0f && pad.leftThumbstickX == 1.0f && pad.leftThumbstickY == -1.0f, 10);

    reading->lpVtbl->GetDevice(reading, &device);
    need(device != 0, 11);
    info = device->lpVtbl->GetDeviceInfo(device);
    need(info != 0 && read32(info, 0) == 0x140, 12);
    need(read16(info, 4) == 0x045e && read16(info, 6) == 0x0b12, 13);
    need((read32(info, 104) & KIND_GAMEPAD) != 0, 14);
    need(input->lpVtbl->FindDeviceFromId(input, (const u8 *)info + 32, &found) == 0 && found == device, 15);
    need(input->lpVtbl->FindDeviceFromObject(input, device, &found_object) == 0 && found_object == device, 46);
    need(device->lpVtbl->GetDeviceStatus(device) == 7, 47);

    need(input->lpVtbl->GetCurrentReading(input, KIND_KEYBOARD, 0, &previous) == 0 && previous != 0, 16);
    need(previous->lpVtbl->GetKeyCount(previous) == 1, 17);
    need(previous->lpVtbl->GetKeyState(previous, 2, keys) == 1 && keys[0].virtualKey == 65, 18);
    need(previous->lpVtbl->GetKeyState(previous, 1, 0) == 0, 19);
    previous->lpVtbl->Release(previous);

    need(input->lpVtbl->GetCurrentReading(input, KIND_MOUSE, 0, &previous) == 0 && previous != 0, 20);
    need(previous->lpVtbl->GetMouseState(previous, &mouse) != 0, 21);
    need(mouse.positionX == 12, 42);
    need(mouse.positionY == -7, 43);
    need(mouse.wheelX == 3, 44);
    need((mouse.buttons & 5) == 5, 45);
    previous->lpVtbl->Release(previous);

    need(input->lpVtbl->CreateDispatcher(input, &dispatcher) == 0 && dispatcher != 0, 23);
    need(input->lpVtbl->RegisterDeviceCallback(input, 0, KIND_GAMEPAD, STATUS_ANY, BLOCKING_ENUMERATION, (void *)0xfedcba0987654321ULL, device_callback, &device_token) == 0 && device_token != 0, 24);
    need(input->lpVtbl->RegisterReadingCallback(input, 0, KIND_GAMEPAD, 0.0f, (void *)0x1234567890abcdefULL, reading_callback, &read_token) == 0 && read_token != 0, 25);
    expected_device_token = device_token;
    expected_reading_token = read_token;

    need(dispatcher->lpVtbl->Dispatch(dispatcher, 0) == 0, 48);
    need(XenoraGameInputFixturePublish(1) == 0, 26);
    need(dispatcher->lpVtbl->Dispatch(dispatcher, 0) == 0, 27);
    need(device_calls == 1 && reading_calls == 1, 28);
    need(device_bad == 0 && reading_bad == 0, 29);
    need(reading_button_seen == 0x8, 30);
    need(reading_sequence != 0, 31);

    input->lpVtbl->StopCallback(input, read_token);
    need(XenoraGameInputFixturePublish(2) == 0, 32);
    dispatcher->lpVtbl->Dispatch(dispatcher, 1000000);
    need(reading_calls == 1, 33);
    need(input->lpVtbl->UnregisterCallback(input, read_token, 0) != 0, 34);
    need(input->lpVtbl->UnregisterCallback(input, read_token, 0) == 0, 35);

    need(input->lpVtbl->GetPreviousReading(input, reading, KIND_GAMEPAD, 0, &previous) == 0x838a0003, 36);
    need(input->lpVtbl->GetNextReading(input, reading, KIND_GAMEPAD, 0, &next) == 0 && next != 0, 37);
    need(next->lpVtbl->GetSequenceNumber(next, KIND_GAMEPAD) > reading->lpVtbl->GetSequenceNumber(reading, KIND_GAMEPAD), 38);
    need(input->lpVtbl->GetTemporalReading(input, 50, 0, &temporal) == 0 && temporal != 0, 39);
    need(temporal->lpVtbl->GetTimestamp(temporal) <= 50, 40);
    need(input->lpVtbl->GetCurrentReading(input, KIND_GAMEPAD, 0, 0) == 0x80004003, 41);

    temporal->lpVtbl->Release(temporal);
    next->lpVtbl->Release(next);
    reading->lpVtbl->Release(reading);
    found_object->lpVtbl->Release(found_object);
    found->lpVtbl->Release(found);
    device->lpVtbl->Release(device);
    dispatcher->lpVtbl->Release(dispatcher);
    input->lpVtbl->Release(input);
    input->lpVtbl->Release(input);
    ExitProcess(0);
}

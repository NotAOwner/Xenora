# Host GameInput-style device and reading model

`xenora-gameinput` is an original host-only middleware model informed by
public Microsoft GameInput concepts. It provides deterministic synthetic
keyboard, mouse and gamepad devices plus immutable timestamped input snapshots.
The crate itself remains ABI-independent middleware: it does not implement
COM, vtables, XInput or physical macOS HID capture. The loader now uses this
host model as the deterministic backing store for the bounded guest GameInput
v0 nano-COM subset documented in
[GameInput v0 guest interface](../interfaces.md#gameinput-v0-guest-interface).
That guest bridge is synthetic input plumbing, not Windows or Xbox comparison
evidence, and it does not capture physical HID devices outside the host
application's existing input path.

## Devices and lifecycle

`GameInputHost` starts empty. A caller explicitly connects a synthetic
`DeviceDescriptor` with a keyboard, mouse or gamepad kind, printable ASCII
display name of at most 128 bytes, and public fixture vendor/product values.
At most 16 devices may be connected. Connection IDs are process-local,
monotonic and never reused. Disconnecting a device keeps its immutable metadata
and historical snapshots queryable but rejects new readings.

Closing the host expires subsequent device, reading, registration and dispatch
operations. Already returned snapshots remain ordinary immutable values owned
by their callers.

## Readings

Producers publish complete state snapshots with explicit nonzero microsecond
timestamps. A timestamp cannot regress for one connection episode. Payload kind
must match device kind:

- gamepad button bits, two 16-bit triggers and four signed 16-bit stick axes;
- keyboard bitmask lanes for virtual keys 0 through 255;
- mouse x/y/wheel values and independent button bits.

The exact semantics are Xenora host-model semantics, not a claim about the
numeric layout of Microsoft's ABI. At most 1,024 readings are retained across
all devices; oldest snapshots are evicted only after newer snapshots exist.
Queries support newest/current, sequence-next, sequence-previous and
latest-at-or-before-timestamp lookup across all devices, one device or one
device kind.

## Callback dispatch

At most 64 device callbacks may be registered. Connect and disconnect events
are queued per callback, each bounded to 256 undispatched events. If any active
queue is full, the lifecycle operation fails before mutating device state, so
backpressure is explicit and atomic. `dispatch_device_callbacks` invokes queued
callbacks only when the input-state lock is not held. `stop_callback` prevents
future collection and dispatch; `unregister_callback` removes the callback and
discards pending events.

## Unsupported contracts

No physical controller capture outside the host application input path,
keyboard-layout translation, guide-button handling, aggregate-device emulation,
temporal interpolation beyond exact snapshot lookup, force-feedback effect
objects, raw HID reports or commercial-title behavior is implemented or
claimed. In the guest bridge, XInput gamepad snapshots and session keyboard /
mouse state are mirrored into this host model, and GameInput rumble floats are
translated back to the bounded XInput motor command path. COM object lifetimes,
manual dispatcher reentry and guest registration belong to the loader bridge
rather than this crate.

## Local verification

On Apple M1 Max with Rust debug tests, `cargo test --offline -j 4 -p
xenora-gameinput` passed all 8 integration tests. Coverage includes exact
query ordering, malformed descriptors, wrong payload kinds, zero and regressed
timestamps, device/table lifecycle bounds, callback FIFO order, stop and
unregister behavior, atomic callback backpressure, retained-history eviction,
four-thread independent-device publication with all 25 readings per device
preserved, and 10,000 connect/publish/disconnect churn cycles. This is local
synthetic host evidence only.

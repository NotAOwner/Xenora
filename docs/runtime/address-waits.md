# Guest address waits

Hosted PE programs can import `WaitOnAddress`, `WakeByAddressSingle` and
`WakeByAddressAll` from `api-ms-win-core-synch-l1-2-0.dll`. These services
coordinate threads in one guest process through the cooperative scheduler.

`WaitOnAddress` reads both guest ranges using the requested width of 1, 2,
4 or 8 bytes. Different values return success immediately. An equal value
with a zero timeout returns false with `ERROR_TIMEOUT`. With a nonzero
timeout or `INFINITE`, the caller yields to other guest threads and waits
on the original address. A finite deadline uses the runtime clock. An
invalid width returns false with `ERROR_INVALID_PARAMETER`. An unreadable
range produces a checked guest memory fault. If the scheduler is detached,
a call that would block returns false with `ERROR_NOT_SUPPORTED`.

`WakeByAddressSingle` selects the oldest eligible wait at the supplied
address. `WakeByAddressAll` selects every eligible wait at that address.
An expired or suspended wait does not consume a wake. A wake recorded before
the deadline remains valid until the thread resumes. Waking an address has no
effect on future waiters, and a selected thread can return even if the bytes
still match. A guest should recheck its condition after returning. Thread
exit releases its pending wait.

The public behavior is described in the Microsoft references for
[`WaitOnAddress`](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-waitonaddress),
[`WakeByAddressSingle`](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-wakebyaddresssingle)
and [`WakeByAddressAll`](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-wakebyaddressall).

On Apple Silicon, `cargo test --locked -p xenora-loader --test guest_address_wait`
builds the original C guest with native Clang and LLD, then runs it through
the ARM64 translator with the mock clock at several scheduler quanta. The
guest checks FIFO wake selection, address isolation, suspension, timeouts
and successful worker joins.

## Microsoft STL atomic-wait satellite

The five exports of the Microsoft STL x64 atomic-wait satellite
(`msvcp140_atomic_wait.dll`) are bound for hosted PE programs:

- `__std_atomic_wait_direct`, `__std_atomic_notify_one_direct` and
  `__std_atomic_notify_all_direct` forward to the Win32 waits above, exactly
  as the public STL implementation does. A return value of zero states a
  timeout or refusal, and the last error carries `ERROR_TIMEOUT`,
  `ERROR_INVALID_PARAMETER` or `ERROR_NOT_SUPPORTED`.
- `__std_execution_wait_on_uchar` is the Parallel STL wrapper: an infinite
  one-byte wait whose comparand arrives by value. It reads the byte, returns
  at once when it differs, and otherwise parks in the same address queue.
- `__std_execution_wake_by_address_all` forwards to `WakeByAddressAll`.

Both families share one queue, so a Win32 waiter can be woken by an STL
notify and the reverse. The by-value comparand means the execution wrapper
never reads a guest comparand pointer. The indirect comparator protocol
(`__std_atomic_wait_indirect` and its callback) and the other satellite
exports remain unbound.

On Apple Silicon, `cargo test --locked -p xenora-loader --test
guest_atomic_wait_direct` builds the original C guest with native Clang and
LLD and runs it at scheduler quanta 1, 64 and 1024. The guest mixes both
families, exercises an immediate mismatch, a timeout, a no-scheduler
refusal and an unrelated-address control, and checks an exact mock-clock
total and handle closure.

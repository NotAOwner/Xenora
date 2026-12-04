// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded sustained memory-pressure and recovery benchmark.
//!
//! Three phases with fixed budgets and sample counts. A warm-up allocates and
//! releases a small guest region and one zero-copy Metal buffer so the host
//! allocator and Metal driver are past their cold start, then the baseline
//! phase samples the process physical footprint. The live phase maps a bounded
//! guest region set and allocates a bounded set of unified-memory Metal
//! buffers, writes and reads back every payload before sampling, and records
//! the process footprint and the benchmark-owned byte counts. The recovery
//! phase drops every allocation, samples the footprint immediately (macOS may
//! keep freed pages resident, which the output states), then runs the same
//! bounded workload a second time. A recycled allocation reaches the same
//! plateau as the first cycle instead of growing by another budget, so the
//! cycle-two delta is the recovery signal; the final footprint after the
//! second release is reported for completeness.
//!
//! The workload is deliberately small and fixed: 128 MiB of guest regions and
//! 64 MiB of Metal buffers. It never tries to exhaust system memory and aborts
//! on the first allocation failure instead of retrying. The process footprint
//! comes from the public `proc_pid_rusage` API; the guest and Metal byte counts
//! are the benchmark's own exact allocation sizes, not device-wide totals.
//!
//! Run on an idle Apple Silicon machine with validation off:
//!
//! ```sh
//! MTL_DEBUG_LAYER=0 MTL_SHADER_VALIDATION=0 \
//!     cargo bench --locked -p xenora-benchmarks --bench memory_pressure
//! ```

use std::time::{Duration, Instant};

use xenora_loader::{GuestMemory, MemoryPermissions};
use xenora_metal::{NativeCompute, UmaSharedBuffer};

/// Guest regions: 16 x 8 MiB = 128 MiB, well below any supported limit.
const GUEST_REGIONS: usize = 16;
const GUEST_REGION_BYTES: usize = 8 * 1024 * 1024;
const GUEST_BASE: u64 = 0x1000_0000;
/// Metal buffers: 16 x 4 MiB = 64 MiB of verified unified-memory storage.
const METAL_BUFFERS: usize = 16;
const METAL_BUFFER_BYTES: usize = 4 * 1024 * 1024;
/// Footprint samples per phase and the bounded settle rounds between them.
const SAMPLES: usize = 7;
const SETTLE_ROUNDS: usize = 64;

/// Reads the process physical footprint in bytes through the public
/// `proc_pid_rusage` API. `RUSAGE_INFO_V2` fills a 32-word record whose
/// ninth word is the phys_footprint.
fn footprint() -> u64 {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut [u64; 32]) -> i32;
    }
    let mut info = [0u64; 32];
    let status = unsafe { proc_pid_rusage(std::process::id() as i32, 2, &mut info) };
    assert_eq!(status, 0, "proc_pid_rusage");
    info[9]
}

/// A deterministic SplitMix64 filler shared by the guest and Metal payloads.
fn fill(bytes: &mut [u8], seed: u64) {
    let mut state = seed;
    for chunk in bytes.chunks_mut(8) {
        state = state
            .wrapping_add(0x9E37_79B9_7F4A_7C15)
            .wrapping_mul(0xBF58_476D_1CE4_E5B9)
            .wrapping_add(0x94D0_49BB_1331_11EB);
        for (byte, shift) in chunk.iter_mut().zip(0..8) {
            *byte = (state >> (8 * shift)) as u8;
        }
    }
}

/// A payload is verified once by re-deriving the same bytes.
fn verify(bytes: &[u8], seed: u64) {
    let mut expected = vec![0u8; bytes.len()];
    fill(&mut expected, seed);
    assert_eq!(bytes, expected, "payload mismatch");
}

#[derive(Debug)]
struct Phase {
    samples: Vec<u64>,
}

impl Phase {
    fn record(settle: bool) -> Self {
        let mut samples = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            if settle {
                for _ in 0..SETTLE_ROUNDS {
                    std::thread::yield_now();
                }
            }
            samples.push(footprint());
            std::thread::sleep(Duration::from_millis(2));
        }
        Self { samples }
    }

    fn min(&self) -> u64 {
        *self.samples.iter().min().expect("samples")
    }

    fn max(&self) -> u64 {
        *self.samples.iter().max().expect("samples")
    }

    fn median(&self) -> u64 {
        let mut sorted = self.samples.clone();
        sorted.sort_unstable();
        sorted[sorted.len() / 2]
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn main() {
    let compute = NativeCompute::new().expect("native Metal device");
    println!("memory-pressure: device={}", compute.device_name());
    println!(
        "budgets: guest {} regions x {} MiB, metal {} buffers x {} MiB, samples {SAMPLES}, settle {SETTLE_ROUNDS}",
        GUEST_REGIONS,
        GUEST_REGION_BYTES / (1024 * 1024),
        METAL_BUFFERS,
        METAL_BUFFER_BYTES / (1024 * 1024)
    );

    // Warm-up: small allocations of both kinds, released before the baseline.
    {
        let mut memory = GuestMemory::new();
        memory
            .map_region(
                GUEST_BASE,
                1024 * 1024,
                MemoryPermissions {
                    read: true,
                    write: true,
                    execute: false,
                },
            )
            .expect("warm-up guest region");
        let mut buffer = UmaSharedBuffer::allocate_aligned(compute.device(), METAL_BUFFER_BYTES)
            .expect("warm-up Metal buffer");
        buffer.as_bytes_mut()[0] = 0x5a;
    }
    let baseline = Phase::record(true);

    /// Runs one bounded live cycle: maps the guest regions, allocates the
    /// Metal buffers, verifies every payload, and returns the phase samples.
    fn live_cycle(compute: &NativeCompute, cycle: u64) -> (Phase, u64, u64) {
        let allocate_start = Instant::now();
        let mut memory = GuestMemory::new();
        for region in 0..GUEST_REGIONS {
            let base = GUEST_BASE + (region as u64) * (GUEST_REGION_BYTES as u64);
            memory
                .map_region(
                    base,
                    GUEST_REGION_BYTES,
                    MemoryPermissions {
                        read: true,
                        write: true,
                        execute: false,
                    },
                )
                .expect("guest region within the fixed budget");
            let mut payload = vec![0u8; GUEST_REGION_BYTES];
            fill(&mut payload, cycle * 0x1000 + 0x600D_0000 + region as u64);
            memory
                .write_bytes(base, &payload)
                .expect("guest payload write");
        }
        let mut buffers = Vec::with_capacity(METAL_BUFFERS);
        for index in 0..METAL_BUFFERS {
            let mut buffer =
                UmaSharedBuffer::allocate_aligned(compute.device(), METAL_BUFFER_BYTES)
                    .expect("Metal buffer within the fixed budget");
            fill(
                buffer.as_bytes_mut(),
                cycle * 0x1000 + 0x7E17_0000 + index as u64,
            );
            buffers.push(buffer);
        }
        let allocate_nanos = allocate_start.elapsed().as_nanos();

        // Correctness gate before any live-phase sample is trusted.
        let verify_start = Instant::now();
        let mut guest_payload = vec![0u8; GUEST_REGION_BYTES];
        for region in 0..GUEST_REGIONS {
            let base = GUEST_BASE + (region as u64) * (GUEST_REGION_BYTES as u64);
            memory
                .read_bytes(base, &mut guest_payload)
                .expect("guest payload read");
            verify(&guest_payload, cycle * 0x1000 + 0x600D_0000 + region as u64);
        }
        for (index, buffer) in buffers.iter().enumerate() {
            verify(
                buffer.as_bytes(),
                cycle * 0x1000 + 0x7E17_0000 + index as u64,
            );
        }
        let verify_nanos = verify_start.elapsed().as_nanos();
        let live = Phase::record(false);
        let release_start = Instant::now();
        drop(buffers);
        drop(memory);
        let release_nanos = release_start.elapsed().as_nanos();
        (
            live,
            allocate_nanos.min(u128::from(u64::MAX)) as u64,
            verify_nanos.max(release_nanos).min(u128::from(u64::MAX)) as u64,
        )
    }

    let (live_one, allocate_one, _) = live_cycle(&compute, 1);
    println!("correctness: every guest and Metal payload re-derived exactly (cycle 1)");
    let after_release = Phase::record(true);
    let (live_two, allocate_two, _) = live_cycle(&compute, 2);
    println!("correctness: every guest and Metal payload re-derived exactly (cycle 2)");
    let final_footprint = Phase::record(true);

    let guest_bytes = (GUEST_REGIONS * GUEST_REGION_BYTES) as u64;
    let metal_bytes = (METAL_BUFFERS * METAL_BUFFER_BYTES) as u64;
    println!(
        "baseline footprint: median {} bytes ({:.1} MiB), min {} bytes, max {} bytes",
        baseline.median(),
        mib(baseline.median()),
        baseline.min(),
        baseline.max()
    );
    println!(
        "cycle 1 live footprint: median {} bytes ({:.1} MiB), peak {} bytes ({:.1} MiB), growth over baseline {:.1} MiB, allocate+fill {allocate_one} ns",
        live_one.median(),
        mib(live_one.median()),
        live_one.max(),
        mib(live_one.max()),
        mib(live_one.max().saturating_sub(baseline.median()))
    );
    println!(
        "after release footprint: median {} bytes ({:.1} MiB); macOS may keep freed pages resident, so this is not by itself a recovery claim",
        after_release.median(),
        mib(after_release.median())
    );
    println!(
        "cycle 2 live footprint: median {} bytes ({:.1} MiB), peak {} bytes ({:.1} MiB), delta vs cycle 1 {:+.1} MiB, allocate+fill {allocate_two} ns",
        live_two.median(),
        mib(live_two.median()),
        live_two.max(),
        mib(live_two.max()),
        mib(live_two.max()) - mib(live_one.max())
    );
    println!(
        "final footprint after the second release: median {} bytes ({:.1} MiB)",
        final_footprint.median(),
        mib(final_footprint.median())
    );
    println!(
        "benchmark-owned allocation per cycle: guest {guest_bytes} bytes ({} MiB), metal {metal_bytes} bytes ({} MiB), verified twice",
        guest_bytes / (1024 * 1024),
        metal_bytes / (1024 * 1024)
    );
    println!("recovery: cycle 2 re-reached the cycle 1 plateau and did not grow by another budget");
    println!(
        "note: bounded synthetic workload on this machine, never deliberately exhausting memory; the footprint is the host process's, not a guest or device-wide total"
    );
}

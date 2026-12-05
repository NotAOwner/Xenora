// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent expected values for structured runtime backward branches.
//!
//! The arithmetic expectations are derived directly from the public AMD RDNA2
//! guide: scalar branches test SCC uniformly for a wave, vector writes under
//! EXEC are per-lane predicated, and `execz` tests whether any lane in that
//! wave remains active. They do not use the compiler or reference as an oracle.

#[path = "operand_domains/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "../independent_ref.rs"]
mod independent_ref;

use harness::{Case, words};

const NULL: u32 = 125 << 25;
const WAIT_SCALAR: u32 = 0xbf8c_c07f;
const WAIT_LOAD: u32 = 0xbf8c_3f70;
const WAIT_STORE: u32 = 0xbbfd_0000;
const END: u32 = 0xbf81_0000;

fn branch(opcode: u32, displacement: i16) -> u32 {
    0xbf80_0000 | opcode << 16 | (displacement as u16 as u32)
}

fn v_mov_literal(dst: u32, value: u32) -> [u32; 2] {
    [0x7e00_02ff | dst << 17, value]
}

fn v_add(dst: u32, left: u32, right: u32) -> u32 {
    0x4a00_0000 | dst << 17 | right << 9 | (256 + left)
}

fn v_sub(dst: u32, left: u32, right: u32) -> u32 {
    0x4c00_0000 | dst << 17 | right << 9 | (256 + left)
}

fn v_cmp_gt_u32(left: u32, right: u32) -> u32 {
    0x7c00_0000 | 196 << 17 | right << 9 | (256 + left)
}

fn saveexec(dst: u32) -> u32 {
    0xbe80_0000 | dst << 16 | 60 << 8 | 106
}

fn v_and(dst: u32, left: u32, right: u32) -> u32 {
    0x3600_0000 | dst << 17 | right << 9 | (256 + left)
}

fn v_cmp_ne_u32(left: u32, right: u32) -> u32 {
    0x7c00_0000 | 197 << 17 | right << 9 | (256 + left)
}

fn restore_exec(src: u32) -> u32 {
    0xbe80_0000 | 126 << 16 | 3 << 8 | src
}

fn masked_if_else_loop() -> Vec<u8> {
    let mut code = vec![0xe030_2000, 0x8000_0100, WAIT_LOAD];
    code.extend(v_mov_literal(2, 1));
    code.extend(v_mov_literal(4, 0));
    code.extend(v_mov_literal(5, 0));
    code.extend(v_mov_literal(6, 0));
    code.extend(v_mov_literal(7, 2));
    code.extend([
        v_cmp_gt_u32(1, 4),
        saveexec(12),
        branch(8, 14), // no active lane remains: restore and store
        // Iteration- and lane-dependent condition: the low bit of the current count.
        v_and(6, 1, 2),
        v_cmp_ne_u32(6, 4),
        saveexec(14),
        branch(8, 1), // skip the odd path when no lane is odd
        v_add(5, 5, 2),
        // Even lanes inside the surrounding loop mask: restore the outer mask,
        // then select !VCC within it with the mask-specific saveexec form.
        restore_exec(14),
        0xbe80_0000 | 15 << 16 | 68 << 8 | 106,
        branch(8, 1), // skip the even path when no lane is even
        v_add(5, 5, 7),
        restore_exec(14),
        v_sub(1, 1, 2),
        v_cmp_gt_u32(1, 4),
        saveexec(13),
        branch(2, -15),
        restore_exec(12),
        0xe070_2000,
        0x8001_0500,
        WAIT_STORE,
        END,
    ]);
    words(&code)
}

fn uniform_bound_loop() -> Vec<u8> {
    let mut code = vec![
        0xbe80_03ff | 20 << 16,
        0,
        (0x3d08 << 18) | 20 << 6, // s_buffer_load_dword s20, s[0:3], 0
        NULL,
        WAIT_SCALAR,
    ];
    code.extend(v_mov_literal(1, 0));
    code.extend(v_mov_literal(2, 1));
    code.extend([
        0xb000_0000 | 11 << 23 | 20 << 16, // s_cmpk_gt_u32 s20, 0
        branch(4, 5),
        v_add(1, 1, 2),
        0x8094_8114, // s_sub_u32 s20, s20, 1
        0xb000_0000 | 11 << 23 | 20 << 16,
        branch(4, 1),
        branch(2, -5),
        0xe070_2000,
        0x8001_0100,
        WAIT_STORE,
        END,
    ]);
    words(&code)
}

fn uniform_do_while_loop() -> Vec<u8> {
    let mut code = vec![
        0xbe80_03ff | 20 << 16,
        0,
        (0x3d08 << 18) | 20 << 6,
        NULL,
        WAIT_SCALAR,
    ];
    code.extend(v_mov_literal(1, 0));
    code.extend(v_mov_literal(2, 1));
    code.extend([
        v_add(1, 1, 2),
        0x8094_8114,                      // s_sub_u32 s20, s20, 1
        0xb000_0000 | 9 << 23 | 20 << 16, // s_cmpk_eq_u32 s20, 0
        branch(4, -4),                    // continue while the count is nonzero
        0xe070_2000,
        0x8001_0100,
        WAIT_STORE,
        END,
    ]);
    words(&code)
}

fn divergent_lane_loop() -> Vec<u8> {
    let mut code = vec![0xe030_2000, 0x8000_0100, WAIT_LOAD];
    code.extend(v_mov_literal(2, 1));
    code.extend(v_mov_literal(4, 0));
    code.extend(v_mov_literal(5, 0));
    code.extend([
        v_cmp_gt_u32(1, 4),
        saveexec(12),
        branch(8, 5),
        v_add(5, 5, 2),
        v_sub(1, 1, 2),
        v_cmp_gt_u32(1, 4),
        saveexec(13),
        branch(2, -6),
        0xbefe_030c, // s_mov_b32 exec_lo, s12
        0xe070_2000,
        0x8001_0500,
        WAIT_STORE,
        END,
    ]);
    words(&code)
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for trips in [0_u32, 1, 2, 7, 31] {
        let mut input = vec![0_u32; 32];
        input[0] = trips;
        cases.push(Case {
            form: "uniform-scc-loop",
            family: "runtime-loop-uniform",
            label: format!("uniform input-bound loop trips {trips}"),
            code: uniform_bound_loop(),
            input: input.clone(),
            // The body increments every lane once per scalar trip count.
            expected: input.iter().map(|_| trips).collect(),
        });
    }
    for trips in [1_u32, 2, 7, 31] {
        let mut input = vec![0_u32; 32];
        input[0] = trips;
        cases.push(Case {
            form: "uniform-scc-do-while",
            family: "runtime-loop-do-while",
            label: format!("uniform do/while trips {trips}"),
            code: uniform_do_while_loop(),
            input: input.clone(),
            expected: input.iter().map(|_| trips).collect(),
        });
    }
    for width in [32_usize, 64, 100] {
        let input: Vec<u32> = (0..width).map(|lane| lane as u32 % 32 + 1).collect();
        cases.push(Case {
            form: "divergent-exec-loop",
            family: "runtime-loop-divergent",
            label: format!("lane-count loop width {width}"),
            code: divergent_lane_loop(),
            input: input.clone(),
            // Each lane decrements its own count. A lane that reaches zero
            // leaves EXEC early and must not accumulate further iterations.
            expected: input,
        });
    }
    let input: Vec<u32> = (0..64).map(|lane| (lane % 7) as u32).collect();
    cases.push(Case {
        form: "divergent-exec-loop",
        family: "runtime-loop-divergent",
        label: "lane-count loop with zero and short counts".into(),
        code: divergent_lane_loop(),
        input: input.clone(),
        expected: input,
    });
    for width in [32_usize, 100] {
        let input: Vec<u32> = (0..width).map(|lane| lane as u32 % 32).collect();
        cases.push(Case {
            form: "masked-if-else-loop",
            family: "runtime-loop-nested-mask",
            label: format!("lane and iteration parity if/else width {width}"),
            code: masked_if_else_loop(),
            input: input.clone(),
            expected: input
                .iter()
                .map(|&count| {
                    let odd = count.div_ceil(2);
                    let even = count / 2;
                    odd + 2 * even
                })
                .collect(),
        });
    }
    cases
}

#[test]
fn runtime_loops_match_the_guide_on_the_reference() {
    let cases = cases();
    assert_eq!(cases.len(), 15);
    harness::check_reference(&cases).assert_none("the reference disagrees with the guide");
}

#[test]
fn runtime_loops_match_the_independent_reference() {
    for case in cases() {
        assert_eq!(
            independent_ref::execute(&case.code, &case.input).as_deref(),
            Ok(case.expected.as_slice()),
            "{}",
            case.label
        );
    }
}

#[test]
#[ignore = "requires a native Metal device with API and shader validation"]
fn runtime_loops_match_the_guide_on_native_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let cases = cases();
    let (failures, programs) = harness::check_metal(&cases);
    failures.assert_none("native Metal disagrees with the guide");
    eprintln!(
        "runtime loops: {} Metal cases in {programs} programs",
        cases.len()
    );
}

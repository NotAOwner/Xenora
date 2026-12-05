// SPDX-License-Identifier: GPL-3.0-or-later

//! Focused compiler tests for structured runtime backward branches.

use xenora_shader::{Architecture, compile};

const NULL: u32 = 125 << 25;
const WAIT_SCALAR: u32 = 0xbf8c_c07f;
const WAIT_LOAD: u32 = 0xbf8c_3f70;
const WAIT_STORE: u32 = 0xbbfd_0000;
const END: u32 = 0xbf81_0000;

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn branch(opcode: u32, displacement: i16) -> u32 {
    0xbf80_0000 | opcode << 16 | (displacement as u16 as u32)
}

fn v_mov_literal(dst: u32, value: u32) -> [u32; 2] {
    [0x7e00_02ff | dst << 17, value]
}

fn v_add(dst: u32, left: u32, right: u32) -> u32 {
    0x4a00_0000 | dst << 17 | right << 9 | (256 + left)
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
        (0x3d08 << 18) | 20 << 6,
        NULL,
        WAIT_SCALAR,
    ];
    code.extend(v_mov_literal(1, 0));
    code.extend(v_mov_literal(2, 1));
    code.extend([
        0xb000_0000 | 11 << 23 | 20 << 16, // s_cmpk_gt_u32 s20, 0
        branch(4, 5),                      // zero trips exit to the store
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

fn v_sub(dst: u32, left: u32, right: u32) -> u32 {
    0x4c00_0000 | dst << 17 | right << 9 | (256 + left)
}

fn v_cmp_gt_u32(left: u32, right: u32) -> u32 {
    0x7c00_0000 | 196 << 17 | right << 9 | (256 + left)
}

fn saveexec(dst: u32) -> u32 {
    (0xbe8c_3c6a & !(0x7f << 16)) | dst << 16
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
        branch(8, 5), // no active lane remains: restore and store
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

#[test]
fn compiles_a_uniform_runtime_loop() {
    let shader = compile(Architecture::Gfx1030, &uniform_bound_loop()).unwrap();
    assert!(shader.msl.contains("while (true)"), "{}", shader.msl);
    assert!(shader.msl.contains("break"), "{}", shader.msl);
}

#[test]
fn compiles_a_divergent_exec_loop() {
    let shader = compile(Architecture::Gfx1030, &divergent_lane_loop()).unwrap();
    assert!(
        shader.msl.contains("metal::simd_any(xenora_exec)"),
        "{}",
        shader.msl
    );
    assert!(
        shader.msl.contains("xenora_ballot32(xenora_exec)"),
        "{}",
        shader.msl
    );
    assert!(
        shader
            .msl
            .contains("if (xenora_exec) { v[5] = v[5] + v[2]; }"),
        "{}",
        shader.msl
    );
}

fn verify_error(code: &[u8]) -> (usize, &'static str) {
    match compile(Architecture::Gfx1030, code).unwrap_err() {
        xenora_shader::CompileError::Verify { offset, reason } => (offset, reason),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn rejects_a_loop_without_progress() {
    // v2 is zero: every active lane adds zero forever. Even though the CFG is
    // structured, the induction variable proof must refuse it rather than
    // emitting a hidden iteration guard.
    let mut code = vec![0xe030_2000, 0x8000_0100, WAIT_LOAD];
    code.extend(v_mov_literal(2, 0));
    code.extend(v_mov_literal(4, 0));
    code.extend([
        v_cmp_gt_u32(1, 4),
        saveexec(12),
        v_add(1, 1, 2),
        v_cmp_gt_u32(1, 4),
        saveexec(13),
        branch(9, -5), // s_cbranch_execnz: do/while latch
        restore_exec(12),
        0xe070_2000,
        0x8001_0100,
        WAIT_STORE,
        END,
    ]);
    let (_, reason) = verify_error(&words(&code));
    assert_eq!(
        reason,
        "runtime loop termination is not provable in the structured subset"
    );
}

#[test]
fn rejects_a_loop_counter_written_outside_the_induction_step() {
    let mut code = divergent_lane_loop();
    let add = v_add(5, 5, 2).to_le_bytes();
    let at = code.windows(4).position(|word| word == add).unwrap();
    // This replacement writes the loop counter outside the single countdown
    // step, so the execution bound is no longer inductive even though the CFG
    // still has the same shape.
    code[at..at + 4].copy_from_slice(&v_add(1, 2, 2).to_le_bytes());
    let (_, reason) = verify_error(&code);
    assert_eq!(
        reason,
        "runtime loop termination is not provable in the structured subset"
    );
}

#[test]
fn rejects_memory_inside_a_divergent_loop() {
    let mut code = vec![0xe030_2000, 0x8000_0100, WAIT_LOAD];
    code.extend(v_mov_literal(2, 1));
    code.extend(v_mov_literal(4, 0));
    code.extend(v_mov_literal(5, 0));
    code.extend([
        v_cmp_gt_u32(1, 4),
        saveexec(12),
        branch(8, 7),
        v_add(5, 5, 2),
        v_sub(1, 1, 2),
        v_cmp_gt_u32(1, 4),
        saveexec(13),
        // A byte-for-byte valid lane-local output store, but inside the
        // potentially divergent loop rather than after the restored mask.
        0xe070_2000,
        0x8001_0500,
        branch(2, -8),
        restore_exec(12),
        WAIT_STORE,
        END,
    ]);
    let (_, reason) = verify_error(&words(&code));
    assert_eq!(
        reason,
        "memory in a potentially divergent loop is not verifiable"
    );
}

#[test]
fn rejects_a_jump_into_the_middle_of_a_loop() {
    let mut code = uniform_bound_loop();
    let exit = branch(4, 5).to_le_bytes();
    let at = code.windows(4).position(|word| word == exit).unwrap();
    code[at..at + 4].copy_from_slice(&branch(4, 2).to_le_bytes());
    assert!(compile(Architecture::Gfx1030, &code).is_err());
}

#[test]
fn rejects_a_barrier_inside_a_divergent_loop() {
    let mut code = divergent_lane_loop();
    let add = v_add(5, 5, 2).to_le_bytes();
    let at = code.windows(4).position(|word| word == add).unwrap();
    code[at..at + 4].copy_from_slice(&(0xbf80_0000u32 | 10 << 16).to_le_bytes());
    let (_, reason) = verify_error(&code);
    assert_eq!(
        reason,
        "s_barrier inside a potentially divergent loop is not verifiable"
    );
}

#[test]
fn rejects_overlapping_unstructured_backward_branches() {
    let mut code = Vec::new();
    code.extend(v_mov_literal(1, 0));
    code.extend([
        v_add(1, 1, 1),
        v_add(1, 1, 1),
        branch(2, -2), // back to the first add
        branch(2, -2), // back to the second add: overlapping ranges
        END,
    ]);
    let (_, reason) = verify_error(&words(&code));
    assert!(
        reason.contains("backward branch") || reason.contains("irreducible"),
        "{reason}"
    );
}

#[test]
fn rejects_uninitialized_loop_state_instead_of_zeroing_it() {
    // Removing the accumulator initialization must not become an implicit
    // zero in the mutable MSL register array.
    let mut code = vec![0xe030_2000, 0x8000_0100, WAIT_LOAD];
    code.extend(v_mov_literal(2, 1));
    code.extend(v_mov_literal(4, 0));
    code.extend([
        v_cmp_gt_u32(1, 4),
        saveexec(12),
        branch(8, 5),
        v_add(5, 5, 2),
        v_sub(1, 1, 2),
        v_cmp_gt_u32(1, 4),
        saveexec(13),
        branch(2, -6),
        restore_exec(12),
        0xe070_2000,
        0x8001_0500,
        WAIT_STORE,
        END,
    ]);
    let (_, reason) = verify_error(&words(&code));
    assert_eq!(reason, "read from uninitialized VGPR");
}

#[test]
fn rejects_a_vector_first_written_inside_runtime_control() {
    let mut code = divergent_lane_loop();
    let add = v_add(5, 5, 2).to_le_bytes();
    let at = code.windows(4).position(|word| word == add).unwrap();
    code[at..at + 4].copy_from_slice(&v_add(6, 2, 2).to_le_bytes());
    let (_, reason) = verify_error(&code);
    assert_eq!(reason, "runtime control writes an uninitialized VGPR");
}

#[test]
fn rejects_an_uninitialized_scalar_loop_counter() {
    let mut code = Vec::new();
    code.extend(v_mov_literal(1, 0));
    code.extend(v_mov_literal(2, 1));
    code.extend([
        0xb000_0000 | 11 << 23 | 20 << 16,
        branch(4, 5),
        v_add(1, 1, 2),
        0x8094_8114,
        0xb000_0000 | 11 << 23 | 20 << 16,
        branch(4, 1),
        branch(2, -5),
        0xe070_2000,
        0x8001_0100,
        WAIT_STORE,
        END,
    ]);
    let (_, reason) = verify_error(&words(&code));
    assert_eq!(reason, "read from uninitialized SGPR");
}

#[test]
fn compiles_the_masked_if_else_and_do_while_forms() {
    for (name, code) in [
        ("masked", masked_if_else_loop()),
        ("do-while", uniform_do_while_loop()),
    ] {
        let shader = compile(Architecture::Gfx1030, &code).unwrap();
        assert!(shader.msl.contains("while"), "{name}: {}", shader.msl);
    }
}

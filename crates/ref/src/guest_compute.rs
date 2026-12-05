// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent group-wide CPU execution for bounded synthetic compute dispatches.

use super::{
    BranchCondition, BufferLoadWidth, BufferStoreWidth, CompareSource, DecodedInstruction, Op,
    ReferenceError, ScalarAlu, Source, VectorInteger, decode, error, vector_alu,
};

pub const MAX_GROUP_WIDTH: u32 = 256;
pub const MAX_GROUP_AXIS: u32 = 64;
pub const MAX_GROUPS: u32 = 256;
pub const MAX_THREADS: u32 = 65536;
pub const MAX_BUFFER_WORDS: usize = 65536;
pub const MAX_LOOP_ITERATIONS: u32 = 64;
const LDS_WORDS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dispatch {
    pub thread_group_count: [u32; 3],
    pub group_width: u32,
    pub cbv: Vec<u32>,
    pub srv: [Vec<u32>; 4],
    pub uav: [Vec<u32>; 4],
}

impl Dispatch {
    pub fn validate(&self) -> Result<(), ReferenceError> {
        if self.group_width == 0
            || self.group_width > MAX_GROUP_WIDTH
            || !self.group_width.is_multiple_of(32)
            || self
                .thread_group_count
                .iter()
                .any(|axis| *axis == 0 || *axis > MAX_GROUP_AXIS)
        {
            return Err(error(0, "invalid guest compute group dimensions"));
        }
        let groups: u32 = self.thread_group_count.iter().product();
        if groups > MAX_GROUPS || groups * self.group_width > MAX_THREADS {
            return Err(error(0, "guest compute dispatch exceeds thread limit"));
        }
        if std::iter::once(&self.cbv)
            .chain(self.srv.iter())
            .chain(self.uav.iter())
            .any(|buffer| buffer.len() > MAX_BUFFER_WORDS)
        {
            return Err(error(0, "guest compute buffer exceeds word limit"));
        }
        Ok(())
    }
}

fn slot(resource: u8) -> usize {
    usize::from(resource / 4)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    Ready,
    Vector,
    Scalar,
}

#[derive(Clone, Copy)]
struct Register {
    value: u32,
    wait: Wait,
}

type Registers<const N: usize> = [Option<Register>; N];

fn read<const N: usize>(
    registers: &Registers<N>,
    index: u8,
    offset: usize,
) -> Result<u32, ReferenceError> {
    match registers.get(usize::from(index)).copied().flatten() {
        Some(Register {
            value,
            wait: Wait::Ready,
        }) => Ok(value),
        _ => Err(error(
            offset,
            "guest compute source is uninitialized or pending a wait",
        )),
    }
}

fn write<const N: usize>(
    registers: &mut Registers<N>,
    index: u8,
    minimum: u8,
    value: u32,
    wait: Wait,
    offset: usize,
) -> Result<(), ReferenceError> {
    let destination = registers
        .get_mut(usize::from(index))
        .filter(|_| index >= minimum)
        .ok_or_else(|| error(offset, "guest compute destination is reserved"))?;
    if destination.is_some_and(|register| register.wait != Wait::Ready) {
        return Err(error(
            offset,
            "guest compute destination overwritten before wait",
        ));
    }
    *destination = Some(Register { value, wait });
    Ok(())
}

fn complete<const N: usize>(registers: &mut Registers<N>, wait: Wait) {
    for register in registers.iter_mut().flatten() {
        if register.wait == wait {
            register.wait = Wait::Ready;
        }
    }
}

fn source<const N: usize>(
    registers: &Registers<N>,
    operand: Source,
    offset: usize,
) -> Result<u32, ReferenceError> {
    match operand {
        Source::Register(index) => read(registers, index, offset),
        Source::Immediate(value) => Ok(value),
    }
}

fn compare_source(
    v: &Registers<256>,
    s: &Registers<106>,
    operand: CompareSource,
    offset: usize,
) -> Result<u32, ReferenceError> {
    match operand {
        CompareSource::Vector(index) => read(v, index, offset),
        CompareSource::Scalar(index) => read(s, index, offset),
        CompareSource::Immediate(value) => Ok(value),
    }
}

fn lds_index(address: u32, immediate: u16, offset: usize) -> Result<usize, ReferenceError> {
    let address = u64::from(address) + u64::from(immediate);
    if !address.is_multiple_of(4) || address / 4 >= LDS_WORDS as u64 {
        return Err(error(
            offset,
            "guest compute LDS address out of range or unaligned",
        ));
    }
    Ok((address / 4) as usize)
}

fn verify_program(program: &[DecodedInstruction]) -> Result<Option<usize>, ReferenceError> {
    if program
        .last()
        .is_none_or(|instruction| instruction.op != Op::End)
    {
        return Err(error(0, "guest compute requires terminal s_endpgm"));
    }
    let mut accesses = [0_u8; 8];
    let mut loop_header = None;
    for (pc, instruction) in program.iter().enumerate() {
        let offset = instruction.offset;
        match instruction.op {
            Op::Load {
                resource,
                width: BufferLoadWidth::Dword,
                ..
            } if resource < 32 => {
                accesses[slot(resource)] |= 1;
            }
            Op::Store {
                resource,
                index: 0,
                width: BufferStoreWidth::Dword,
                ..
            } if (16..32).contains(&resource) => {
                accesses[slot(resource)] |= 2;
            }
            Op::AtomicAdd {
                resource,
                returning: false,
                ..
            } if (16..32).contains(&resource) => {
                accesses[slot(resource)] |= 4;
            }
            Op::ScalarLoad {
                resource: 32,
                register: None,
                dwords: 1,
                offset: address,
                data,
            } if address.is_multiple_of(4) && address < 4096 && (36..106).contains(&data) => {}
            Op::Move(..)
            | Op::MoveScalar(..)
            | Op::Add(..)
            | Op::Vector(
                super::VectorAlu::ShiftLeft
                | super::VectorAlu::ShiftRight
                | super::VectorAlu::And
                | super::VectorAlu::Or
                | super::VectorAlu::Xor,
                ..,
            )
            | Op::VectorInteger(
                VectorInteger::Add | VectorInteger::Subtract | VectorInteger::SubtractReverse,
                ..,
            )
            | Op::ScalarMove(..)
            | Op::Scalar(
                ScalarAlu::Subtract
                | ScalarAlu::Add
                | ScalarAlu::And
                | ScalarAlu::Or
                | ScalarAlu::Xor,
                ..,
            )
            | Op::WaitRead
            | Op::WaitWrite
            | Op::WaitScalar
            | Op::DataShareRead { .. }
            | Op::DataShareAtomicAdd { .. }
            | Op::Barrier => {}
            Op::CompareEqual(..)
                if program
                    .get(pc + 1)
                    .is_some_and(|next| matches!(next.op, Op::Branch { .. })) => {}
            Op::DataShareWrite {
                addr, offset: 0, ..
            } if pc >= 2 => {
                let Op::Vector(super::VectorAlu::ShiftLeft, dst, count, 1) = program[pc - 1].op
                else {
                    return Err(error(
                        offset,
                        "guest compute LDS write requires local-lane address proof",
                    ));
                };
                if dst != addr || program[pc - 2].op != Op::Move(count, Source::Immediate(2)) {
                    return Err(error(
                        offset,
                        "guest compute LDS write requires local-lane address proof",
                    ));
                }
            }
            Op::Branch {
                target,
                condition: BranchCondition::SccZero,
            } if loop_header.is_none() && pc >= 2 => {
                let Op::Scalar(
                    ScalarAlu::Subtract,
                    counter,
                    Source::Register(input),
                    Source::Immediate(1),
                ) = program[pc - 2].op
                else {
                    return Err(error(offset, "guest compute loop requires decrement"));
                };
                if counter != input
                    || program[pc - 1].op
                        != Op::CompareEqual(Source::Register(counter), Source::Immediate(0))
                    || target >= program[pc - 2].offset
                {
                    return Err(error(
                        offset,
                        "guest compute loop requires compare and backward branch",
                    ));
                }
                let mut seeds = 0;
                for candidate in &program[..pc - 2] {
                    match candidate.op {
                        Op::ScalarLoad {
                            data,
                            resource: 32,
                            offset: 0,
                            register: None,
                            dwords: 1,
                        } if data == counter && candidate.offset < target => seeds += 1,
                        Op::ScalarLoad { data, .. }
                        | Op::ScalarMove(data, _)
                        | Op::Scalar(_, data, ..)
                            if data == counter =>
                        {
                            return Err(error(
                                offset,
                                "guest compute loop counter modified outside decrement",
                            ));
                        }
                        _ => {}
                    }
                }
                if seeds != 1 {
                    return Err(error(
                        offset,
                        "guest compute loop requires a single CBV seed",
                    ));
                }
                let header = program
                    .binary_search_by_key(&target, |item| item.offset)
                    .unwrap();
                for candidate in &program[header..(header + 2).min(pc - 2)] {
                    if matches!(candidate.op, Op::DataShareWrite { .. }) {
                        return Err(error(
                            offset,
                            "guest compute loop LDS address proof must occur within loop",
                        ));
                    }
                }
                loop_header = Some(header);
            }
            Op::End if pc + 1 == program.len() => {}
            _ => return Err(error(offset, "unsupported guest compute instruction")),
        }
    }
    if accesses[4..].iter().any(|kind| kind.count_ones() > 1) {
        return Err(error(
            0,
            "guest compute UAV slot mixes read, store or atomic access",
        ));
    }
    Ok(loop_header)
}

/// Execute an independently decoded dispatch, preserving its initial UAV images.
pub fn execute(code: &[u8], dispatch: &Dispatch) -> Result<[Vec<u32>; 4], ReferenceError> {
    dispatch.validate()?;
    if code.len() > super::MAX_CODE_BYTES {
        return Err(error(0, "guest compute code exceeds byte limit"));
    }
    let program = decode(code)?;
    let loop_header = verify_program(&program)?;
    if loop_header.is_some()
        && dispatch
            .cbv
            .first()
            .is_none_or(|value| !(1..=MAX_LOOP_ITERATIONS).contains(value))
    {
        return Err(error(0, "guest compute loop exceeds iteration limit"));
    }
    let mut output = dispatch.uav.clone();
    for group in 0..dispatch.thread_group_count.iter().product() {
        execute_group(&program, loop_header, dispatch, group, &mut output)?;
    }
    Ok(output)
}

fn memory_pending(
    lanes: &[Registers<256>],
    scalar: &Registers<106>,
    lds_pending: bool,
    writes: &[bool; 4],
) -> bool {
    // Every lane executes the same instructions and waits, so register
    // readiness is uniform even when the values and addresses differ.
    lds_pending
        || writes.contains(&true)
        || lanes[0].iter().flatten().any(|reg| reg.wait != Wait::Ready)
        || scalar.iter().flatten().any(|reg| reg.wait != Wait::Ready)
}

fn execute_group(
    program: &[DecodedInstruction],
    loop_header: Option<usize>,
    dispatch: &Dispatch,
    group: u32,
    output: &mut [Vec<u32>; 4],
) -> Result<(), ReferenceError> {
    let mut lanes = vec![[None; 256]; dispatch.group_width as usize];
    for (index, v) in lanes.iter_mut().enumerate() {
        v[0] = Some(Register {
            value: group * dispatch.group_width + index as u32,
            wait: Wait::Ready,
        });
        v[1] = Some(Register {
            value: index as u32,
            wait: Wait::Ready,
        });
        v[2] = Some(Register {
            value: group,
            wait: Wait::Ready,
        });
    }
    let mut s: Registers<106> = [None; 106];
    let mut lds = [0_u32; LDS_WORDS];
    let mut lds_pending = false;
    let mut lds_barrier = false;
    let mut write_pending = [false; 4];
    let mut scc = None;
    let mut branches = 0;
    let mut pc = 0;
    while pc < program.len() {
        let instruction = program[pc];
        let offset = instruction.offset;
        if loop_header == Some(pc)
            && (lds_barrier || memory_pending(&lanes, &s, lds_pending, &write_pending))
        {
            return Err(error(
                offset,
                "guest compute loop header requires completed waits and barriers",
            ));
        }
        match instruction.op {
            Op::ScalarLoad {
                data,
                offset: address,
                ..
            } => {
                let value = *dispatch
                    .cbv
                    .get((address / 4) as usize)
                    .ok_or_else(|| error(offset, "guest compute CBV access out of bounds"))?;
                write(&mut s, data, 36, value, Wait::Scalar, offset)?;
            }
            Op::ScalarMove(dst, operand) => {
                let value = source(&s, operand, offset)?;
                write(&mut s, dst, 36, value, Wait::Ready, offset)?;
            }
            Op::Scalar(operator, dst, left, right) => {
                let left = source(&s, left, offset)?;
                let right = source(&s, right, offset)?;
                let value = match operator {
                    ScalarAlu::Subtract => left.wrapping_sub(right),
                    ScalarAlu::Add => left.wrapping_add(right),
                    ScalarAlu::And => left & right,
                    ScalarAlu::Or => left | right,
                    ScalarAlu::Xor => left ^ right,
                    _ => unreachable!(),
                };
                write(&mut s, dst, 36, value, Wait::Ready, offset)?;
            }
            Op::CompareEqual(left, right) => {
                scc = Some(source(&s, left, offset)? == source(&s, right, offset)?);
            }
            Op::Branch { target, .. } => {
                if lds_barrier || memory_pending(&lanes, &s, lds_pending, &write_pending) {
                    return Err(error(
                        offset,
                        "guest compute loop requires completed waits and barriers",
                    ));
                }
                branches += 1;
                if branches > MAX_LOOP_ITERATIONS {
                    return Err(error(offset, "guest compute loop exceeds iteration limit"));
                }
                if scc == Some(false) {
                    pc = program
                        .binary_search_by_key(&target, |item| item.offset)
                        .unwrap();
                    continue;
                }
            }
            Op::WaitRead => {
                for v in &mut lanes {
                    complete(v, Wait::Vector);
                }
            }
            Op::WaitWrite => write_pending.fill(false),
            Op::WaitScalar => {
                complete(&mut s, Wait::Scalar);
                for v in &mut lanes {
                    complete(v, Wait::Scalar);
                }
                lds_pending = false;
            }
            Op::Barrier => {
                if memory_pending(&lanes, &s, lds_pending, &write_pending) {
                    return Err(error(
                        offset,
                        "guest compute barrier requires completed memory waits",
                    ));
                }
                lds_barrier = false;
            }
            Op::DataShareWrite { .. }
            | Op::DataShareRead { .. }
            | Op::DataShareAtomicAdd { .. } => {
                if lds_pending || lds_barrier {
                    return Err(error(
                        offset,
                        "guest compute requires wait and group barrier between LDS operations",
                    ));
                }
                for v in &mut lanes {
                    match instruction.op {
                        Op::DataShareWrite {
                            addr,
                            data0,
                            offset: immediate,
                        } => {
                            let index = lds_index(read(v, addr, offset)?, immediate, offset)?;
                            if index as u32 != read(v, 1, offset)? {
                                return Err(error(
                                    offset,
                                    "guest compute LDS write is not lane disjoint",
                                ));
                            }
                            lds[index] = read(v, data0, offset)?;
                        }
                        Op::DataShareRead {
                            dst,
                            addr,
                            offset: immediate,
                        } => {
                            let index = lds_index(read(v, addr, offset)?, immediate, offset)?;
                            write(v, dst, 3, lds[index], Wait::Scalar, offset)?;
                        }
                        Op::DataShareAtomicAdd {
                            addr,
                            data0,
                            offset: immediate,
                        } => {
                            let index = lds_index(read(v, addr, offset)?, immediate, offset)?;
                            lds[index] = lds[index].wrapping_add(read(v, data0, offset)?);
                        }
                        _ => unreachable!(),
                    }
                }
                lds_pending = true;
                lds_barrier = true;
            }
            Op::End => {
                if memory_pending(&lanes, &s, lds_pending, &write_pending) {
                    return Err(error(
                        offset,
                        "guest compute ends with outstanding memory operations",
                    ));
                }
                return Ok(());
            }
            _ => {
                if matches!(instruction.op, Op::Store { resource, .. } if write_pending[slot(resource) - 4])
                {
                    return Err(error(
                        offset,
                        "guest compute UAV store requires intervening store wait",
                    ));
                }
                for v in &mut lanes {
                    match instruction.op {
                        Op::Load {
                            data,
                            index,
                            resource,
                            ..
                        } => {
                            let index = read(v, index, offset)? as usize;
                            let buffer = if resource < 16 {
                                &dispatch.srv[slot(resource)]
                            } else {
                                &dispatch.uav[slot(resource) - 4]
                            };
                            let value = *buffer.get(index).ok_or_else(|| {
                                error(offset, "guest compute buffer load out of bounds")
                            })?;
                            write(v, data, 3, value, Wait::Vector, offset)?;
                        }
                        Op::Store {
                            data,
                            index,
                            resource,
                            ..
                        }
                        | Op::AtomicAdd {
                            data,
                            index,
                            resource,
                            ..
                        } => {
                            let value = read(v, data, offset)?;
                            let index = read(v, index, offset)? as usize;
                            let destination =
                                output[slot(resource) - 4].get_mut(index).ok_or_else(|| {
                                    error(offset, "guest compute UAV access out of bounds")
                                })?;
                            if matches!(instruction.op, Op::AtomicAdd { .. }) {
                                *destination = destination.wrapping_add(value);
                            } else {
                                *destination = value;
                            }
                            write_pending[slot(resource) - 4] = true;
                        }
                        Op::Move(dst, operand) => {
                            let value = source(v, operand, offset)?;
                            write(v, dst, 3, value, Wait::Ready, offset)?;
                        }
                        Op::MoveScalar(dst, index) => {
                            write(v, dst, 3, read(&s, index, offset)?, Wait::Ready, offset)?;
                        }
                        Op::Add(dst, left, right) => {
                            let value =
                                read(v, left, offset)?.wrapping_add(read(v, right, offset)?);
                            write(v, dst, 3, value, Wait::Ready, offset)?;
                        }
                        Op::Vector(operator, dst, left, right) => {
                            let value = vector_alu(
                                operator,
                                read(v, left, offset)?,
                                read(v, right, offset)?,
                            );
                            write(v, dst, 3, value, Wait::Ready, offset)?;
                        }
                        Op::VectorInteger(operator, dst, left, right) => {
                            let a = compare_source(v, &s, left, offset)?;
                            let b = read(v, right, offset)?;
                            let value = match operator {
                                VectorInteger::Add => a.wrapping_add(b),
                                VectorInteger::Subtract => a.wrapping_sub(b),
                                VectorInteger::SubtractReverse => b.wrapping_sub(a),
                                _ => unreachable!(),
                            };
                            write(v, dst, 3, value, Wait::Ready, offset)?;
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
        pc += 1;
    }
    Err(error(0, "guest compute fell through program"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Original assembler witness (gfx1030). Independently derive the expected
    // group values: each group's first input plus width * loop count.
    const PROGRAM: [u32; 32] = [
        0xf4200910, 0xfa000000, // s_buffer_load_dword s36, s[32:35], 0
        0xbf8cc07f, 0xe0302000, 0x80000300, // buffer_load_dword v3, v0, s[0:3], 0 idxen
        0xbf8c3f70, 0x7e0c0282, // v_mov_b32 v6, 2
        0x340c0306, // v_lshlrev_b32 v6, v6, v1
        0xd8340000, 0x00000306, // ds_write_b32 v6, v3
        0xbf8cc07f, 0xbf8a0000, 0x7e080280, // v_mov_b32 v4, 0
        0x7e0a0281, // v_mov_b32 v5, 1
        0xd8000000, 0x00000504, // loop: ds_add_u32 v4, v5
        0xbf8cc07f, 0xbf8a0000, 0x80a48124, // s_sub_u32 s36, s36, 1
        0xbf068024, // s_cmp_eq_u32 s36, 0
        0xbf84fff9, // s_cbranch_scc0 loop
        0xd8d80000, 0x07000004, // ds_read_b32 v7, v4
        0xbf8cc07f, 0xbf8a0000, 0xe0702000,
        0x80040700, // buffer_store_dword v7, v0, s[16:19], 0 idxen
        0xbbfd0000, 0xe0c82000, 0x80050704, // buffer_atomic_add v7, v4, s[20:23], 0 idxen
        0xbbfd0000, 0xbf810000,
    ];

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    fn dispatch() -> Dispatch {
        Dispatch {
            thread_group_count: [2, 2, 1],
            group_width: 64,
            cbv: vec![3],
            srv: [(10..266).collect(), vec![], vec![], vec![]],
            uav: [vec![0; 256], vec![7, 8], vec![3], vec![4]],
        }
    }

    #[test]
    fn group_private_lds_and_shared_atomic_output() {
        let dispatch = dispatch();
        let result = execute(&bytes(&PROGRAM), &dispatch).unwrap();
        let expected = [202, 266, 330, 394];
        let expected_words: Vec<_> = expected.iter().flat_map(|word| [*word; 64]).collect();
        assert_eq!(result[0], expected_words);
        assert_eq!(result[1], vec![7 + 64 * (202 + 266 + 330 + 394), 8]);
        assert_eq!(result[2], vec![3]);
        assert_eq!(result[3], vec![4]);
        let mut second = dispatch.clone();
        second.uav = result.clone();
        let repeated = execute(&bytes(&PROGRAM), &second).unwrap();
        assert_eq!(repeated[0], expected_words);
        assert_eq!(repeated[1][0], 7 + 128 * (202 + 266 + 330 + 394));
    }

    #[test]
    fn original_dispatch_fixture_all_bindings_and_3d_groups() {
        let code = include_bytes!("../../../fixtures/rdna2/guest-compute-dispatch.bin");
        for (width, seed) in [(64, 1), (256, 64)] {
            let groups = [2, 2, 2];
            let group_count = groups.iter().product::<u32>() as usize;
            let threads = width * group_count;
            let dispatch = Dispatch {
                thread_group_count: groups,
                group_width: width as u32,
                cbv: vec![seed],
                srv: std::array::from_fn(|slot| {
                    (0..threads)
                        .map(|lane| (slot as u32 + 1) * (lane as u32 + 1))
                        .collect()
                }),
                uav: [
                    vec![99; threads],
                    vec![7; group_count],
                    vec![88; threads],
                    vec![u32::MAX - 9, 13],
                ],
            };
            let expected_lanes: Vec<u32> =
                (1..=threads).map(|lane| 10 * lane as u32 * seed).collect();
            let expected_groups: Vec<u32> = expected_lanes
                .chunks_exact(width)
                .map(|lanes| lanes.iter().sum())
                .collect();
            let expected_total = expected_groups
                .iter()
                .copied()
                .fold(u32::MAX - 9, u32::wrapping_add);
            let expected_reduction: Vec<u32> = expected_groups
                .iter()
                .flat_map(|word| std::iter::repeat_n(*word, width))
                .collect();
            let result = execute(code, &dispatch).unwrap();
            assert_eq!(result[0], expected_reduction);
            assert_eq!(
                result[1],
                expected_groups
                    .iter()
                    .map(|word| word + 7)
                    .collect::<Vec<_>>()
            );
            assert_eq!(result[2], expected_lanes);
            assert_eq!(result[3], [expected_total, 13]);
        }
    }

    #[test]
    fn uav_snapshot_is_read_only_within_one_dispatch() {
        let input = Dispatch {
            thread_group_count: [1, 1, 1],
            group_width: 32,
            cbv: vec![],
            srv: std::array::from_fn(|_| vec![]),
            uav: [vec![0; 32], (1..=32).collect(), vec![], vec![]],
        };
        let mut code = [
            0xe0302000, 0x80050300, // buffer_load_dword v3, v0, s[20:23], 0 idxen
            0xbf8c3f70, 0xe0702000,
            0x80040300, // buffer_store_dword v3, v0, s[16:19], 0 idxen
            0xbbfd0000, 0xbf810000,
        ];
        let expected = [input.uav[1].clone(), input.uav[1].clone(), vec![], vec![]];
        assert_eq!(execute(&bytes(&code), &input).unwrap(), expected);
        code[4] = 0x80050300; // refuse stores to the same UAV slot that was read
        assert!(execute(&bytes(&code), &input).is_err());
    }

    #[test]
    fn rejects_missing_wait_barrier_and_initialization() {
        for (index, replacement) in [
            (5, 0xbf8cc07f),  // VMEM read lacks VMEM wait
            (10, 0xbf8c3f70), // LDS write lacks LGKM wait
            (11, 0xbf8cc07f), // LDS write lacks barrier
            (13, 0xbf8cc07f), // v5 not initialized before atomic
            (31, 0xbbfd0000), // program has no terminal end
        ] {
            let mut program = PROGRAM;
            program[index] = replacement;
            assert!(
                execute(&bytes(&program), &dispatch()).is_err(),
                "word {index}"
            );
        }
    }

    #[test]
    fn rejects_malformed_dispatch_and_out_of_bounds_accesses() {
        for width in [0, 31, 257] {
            let mut input = dispatch();
            input.group_width = width;
            assert!(input.validate().is_err());
        }
        for groups in [[0, 1, 1], [65, 1, 1], [64, 64, 1]] {
            let mut input = dispatch();
            input.thread_group_count = groups;
            assert!(input.validate().is_err());
        }
        for loop_count in [0, 65, u32::MAX] {
            let mut input = dispatch();
            input.cbv[0] = loop_count;
            assert!(execute(&bytes(&PROGRAM), &input).is_err());
        }
        let mut input = dispatch();
        input.srv[0].pop();
        assert!(execute(&bytes(&PROGRAM), &input).is_err());
        let mut input = dispatch();
        input.uav[0].pop();
        assert!(execute(&bytes(&PROGRAM), &input).is_err());
        let mut input = dispatch();
        input.uav[1].clear();
        assert!(execute(&bytes(&PROGRAM), &input).is_err());
    }
}

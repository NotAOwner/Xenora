// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded guest compute binding ABI. No guest descriptor contents are interpreted.

use std::fmt::Write;

use xenora_decoder::{
    BufferLoadWidth, BufferStoreWidth, DecodedInstruction, Instruction, ScalarAluOp,
    ScalarCompareOp, ScalarSource, ScalarUnaryOp, VectorAluOp, VectorSource,
};

use crate::{Architecture, CompileError, ENTRY_POINT, decode_fixture};

#[derive(Debug)]
pub struct GuestComputeShader {
    pub msl: String,
    pub cbv_words: usize,
    pub srv: [bool; 4],
    pub uav: [bool; 4],
    /// CBV word indices whose contents must be checked to be in 1..=64.
    pub loop_count_words: Vec<usize>,
}

type Result<T> = std::result::Result<T, CompileError>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Register {
    Uninitialized,
    Ready,
    Pending,
    PendingLds,
}

#[derive(Clone, Copy)]
struct UniformLoop {
    header: usize,
    latch: usize,
    counter: u8,
}

fn reject(offset: usize, reason: &'static str) -> CompileError {
    CompileError::Verify { offset, reason }
}

fn find_loop(code: &[DecodedInstruction]) -> Result<Option<UniformLoop>> {
    let mut result = None;
    for (latch, decoded) in code.iter().enumerate() {
        let Instruction::BranchSccZero { target } = decoded.instruction else {
            continue;
        };
        let failure = || {
            reject(
                decoded.offset,
                "guest compute requires a single bounded uniform countdown loop",
            )
        };
        let header = code
            .binary_search_by_key(&target, |i| i.offset)
            .map_err(|_| failure())?;
        if result.is_some() || latch < 3 || header >= latch - 2 {
            return Err(failure());
        }
        let Instruction::ScalarAlu {
            op: ScalarAluOp::SubU32,
            dst: counter,
            src0: ScalarSource::Register(source),
            src1: ScalarSource::Immediate(1),
        } = code[latch - 2].instruction
        else {
            return Err(failure());
        };
        if source != counter
            || code[latch - 1].instruction
                != (Instruction::ScalarCompare {
                    op: ScalarCompareOp::CmpEqU32,
                    src0: ScalarSource::Register(counter),
                    src1: ScalarSource::Immediate(0),
                })
        {
            return Err(failure());
        }
        let mut seeds = 0;
        for (index, candidate) in code[..latch - 2].iter().enumerate() {
            match candidate.instruction {
                Instruction::ScalarBufferLoad {
                    dst,
                    resource: 32,
                    offset: 0,
                    soffset: None,
                    dwords: 1,
                } if dst == counter && index < header => seeds += 1,
                Instruction::ScalarBufferLoad { dst, .. }
                | Instruction::ScalarAlu { dst, .. }
                | Instruction::ScalarUnary { dst, .. }
                    if dst == counter =>
                {
                    return Err(failure());
                }
                _ => {}
            }
        }
        if seeds != 1 {
            return Err(failure());
        }
        result = Some(UniformLoop {
            header,
            latch,
            counter,
        });
    }
    Ok(result)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UavAccess {
    Unused,
    Read,
    Store,
    Atomic,
}

struct Compiler {
    shader: GuestComputeShader,
    vector: [Register; 256],
    scalar: [Register; 106],
    uav_access: [UavAccess; 4],
    store_pending: [bool; 4],
    lds_pending: bool,
    lds_needs_barrier: bool,
    offset: usize,
}

impl Compiler {
    fn error(&self, reason: &'static str) -> CompileError {
        reject(self.offset, reason)
    }

    fn line(&mut self, line: impl std::fmt::Display) {
        writeln!(self.shader.msl, "    {line}").unwrap();
    }

    fn vread(&self, register: u8) -> Result<String> {
        if self.vector[usize::from(register)] != Register::Ready {
            return Err(self.error("guest VGPR is uninitialized or awaiting a memory wait"));
        }
        Ok(format!("v[{register}]"))
    }

    fn sread(&self, register: u8) -> Result<String> {
        if !(36..106).contains(&register) || self.scalar[usize::from(register)] != Register::Ready {
            return Err(
                self.error("guest SGPR is reserved, uninitialized or awaiting a memory wait")
            );
        }
        Ok(format!("s[{register}]"))
    }

    fn vsource(&self, source: VectorSource) -> Result<String> {
        match source {
            VectorSource::Register(reg) => self.vread(reg),
            VectorSource::Scalar(reg) => self.sread(reg),
            VectorSource::Immediate(word) => Ok(format!("{word}u")),
            _ => Err(self.error("unsupported guest vector source")),
        }
    }

    fn ssource(&self, source: ScalarSource) -> Result<String> {
        match source {
            ScalarSource::Register(reg) => self.sread(reg),
            ScalarSource::Immediate(word) => Ok(format!("{word}u")),
        }
    }

    fn vwrite(&mut self, register: u8, state: Register) -> Result<()> {
        if register < 3
            || matches!(
                self.vector[usize::from(register)],
                Register::Pending | Register::PendingLds
            )
        {
            return Err(self.error("guest VGPR is immutable or has a pending load"));
        }
        self.vector[usize::from(register)] = state;
        Ok(())
    }

    fn swrite(&mut self, register: u8, state: Register) -> Result<()> {
        if !(36..106).contains(&register) || self.scalar[usize::from(register)] == Register::Pending
        {
            return Err(self.error("guest SGPR is reserved or has a pending load"));
        }
        self.scalar[usize::from(register)] = state;
        Ok(())
    }

    fn uav(&mut self, resource: u8, access: UavAccess) -> Result<usize> {
        if !(16..32).contains(&resource) || !resource.is_multiple_of(4) {
            return Err(self.error("invalid guest UAV descriptor"));
        }
        let slot = usize::from((resource - 16) / 4);
        if self.uav_access[slot] != UavAccess::Unused && self.uav_access[slot] != access {
            return Err(self.error("guest UAV cannot mix reads, stores and atomic adds"));
        }
        self.uav_access[slot] = access;
        self.shader.uav[slot] = true;
        Ok(slot)
    }

    fn complete_waits(&self) -> Result<()> {
        if self.store_pending.contains(&true)
            || self.lds_pending
            || self.vector.contains(&Register::Pending)
            || self.vector.contains(&Register::PendingLds)
            || self.scalar.contains(&Register::Pending)
        {
            return Err(self.error("guest compute requires completed memory waits"));
        }
        Ok(())
    }

    fn lds_access(&mut self) -> Result<()> {
        if self.lds_needs_barrier {
            return Err(self.error("guest LDS accesses require an intervening wait and barrier"));
        }
        self.lds_pending = true;
        self.lds_needs_barrier = true;
        Ok(())
    }

    fn instruction(&mut self, code: &[DecodedInstruction], index: usize) -> Result<()> {
        let instruction = code[index].instruction;
        match instruction {
            Instruction::MoveB32 { dst, src } => {
                let source = self.vsource(src)?;
                self.vwrite(dst, Register::Ready)?;
                self.line(format_args!("v[{dst}] = {source};"));
            }
            Instruction::VectorAlu {
                op,
                dst,
                src0,
                src1,
            } => {
                if matches!(
                    op,
                    VectorAluOp::AndB32
                        | VectorAluOp::OrB32
                        | VectorAluOp::XorB32
                        | VectorAluOp::LshlrevB32
                        | VectorAluOp::LshrrevB32
                ) && !matches!(src0, VectorSource::Register(_))
                {
                    return Err(self.error("guest vector logic or shift requires VGPR operands"));
                }
                let a = self.vsource(src0)?;
                let b = self.vread(src1)?;
                let expression = match op {
                    VectorAluOp::AddNcU32 => format!("{a} + {b}"),
                    VectorAluOp::SubNcU32 => format!("{a} - {b}"),
                    VectorAluOp::SubrevNcU32 => format!("{b} - {a}"),
                    VectorAluOp::AndB32 => format!("{a} & {b}"),
                    VectorAluOp::OrB32 => format!("{a} | {b}"),
                    VectorAluOp::XorB32 => format!("{a} ^ {b}"),
                    VectorAluOp::LshlrevB32 => format!("{b} << ({a} & 31u)"),
                    VectorAluOp::LshrrevB32 => format!("{b} >> ({a} & 31u)"),
                    _ => return Err(self.error("unsupported guest vector ALU operation")),
                };
                self.vwrite(dst, Register::Ready)?;
                self.line(format_args!("v[{dst}] = {expression};"));
            }
            Instruction::ScalarUnary {
                op: ScalarUnaryOp::MovB32,
                dst,
                src,
            } => {
                let source = self.ssource(src)?;
                self.swrite(dst, Register::Ready)?;
                self.line(format_args!("s[{dst}] = {source};"));
            }
            Instruction::ScalarAlu {
                op,
                dst,
                src0,
                src1,
            } => {
                let a = self.ssource(src0)?;
                let b = self.ssource(src1)?;
                let expression = match op {
                    ScalarAluOp::AddU32 => format!("{a} + {b}"),
                    ScalarAluOp::SubU32 => format!("{a} - {b}"),
                    ScalarAluOp::AndB32 => format!("{a} & {b}"),
                    ScalarAluOp::OrB32 => format!("{a} | {b}"),
                    ScalarAluOp::XorB32 => format!("{a} ^ {b}"),
                    _ => return Err(self.error("unsupported guest scalar ALU operation")),
                };
                self.swrite(dst, Register::Ready)?;
                self.line(format_args!("s[{dst}] = {expression};"));
            }
            Instruction::ScalarBufferLoad {
                dst,
                resource: 32,
                offset,
                soffset: None,
                dwords: 1,
            } if offset.is_multiple_of(4) && offset < 4096 => {
                self.swrite(dst, Register::Pending)?;
                let word = offset as usize / 4;
                self.shader.cbv_words = self.shader.cbv_words.max(word + 1);
                self.line(format_args!("if ({word}u < params[4]) s[{dst}] = cbv[{word}]; else {{ s[{dst}] = 0; atomic_store_explicit(fault, 1u, memory_order_relaxed); }}"));
            }
            Instruction::BufferLoad {
                data,
                index,
                resource,
                width: BufferLoadWidth::Dword,
            } => {
                let address = self.vread(index)?;
                self.vwrite(data, Register::Pending)?;
                let (param, expression) = if resource < 16 && resource.is_multiple_of(4) {
                    let slot = usize::from(resource / 4);
                    self.shader.srv[slot] = true;
                    (5 + slot, format!("srv{slot}[{address}]"))
                } else {
                    let slot = self.uav(resource, UavAccess::Read)?;
                    (
                        9 + slot,
                        format!(
                            "atomic_load_explicit(&uav{slot}[{address}], memory_order_relaxed)"
                        ),
                    )
                };
                self.line(format_args!("if ({address} < params[{param}]) v[{data}] = {expression}; else {{ v[{data}] = 0; atomic_store_explicit(fault, 1u, memory_order_relaxed); }}"));
            }
            Instruction::BufferStore {
                data,
                index: 0,
                resource,
                width: BufferStoreWidth::Dword,
            } => {
                let value = self.vread(data)?;
                let slot = self.uav(resource, UavAccess::Store)?;
                if self.store_pending[slot] {
                    return Err(self.error("guest UAV store requires an intervening store wait"));
                }
                self.store_pending[slot] = true;
                self.line(format_args!("if (v[0] < params[{}]) atomic_store_explicit(&uav{slot}[v[0]], {value}, memory_order_relaxed); else atomic_store_explicit(fault, 1u, memory_order_relaxed);", 9 + slot));
            }
            Instruction::BufferAtomicAdd {
                data,
                index,
                resource,
                returning: false,
            } => {
                let value = self.vread(data)?;
                let address = self.vread(index)?;
                let slot = self.uav(resource, UavAccess::Atomic)?;
                self.store_pending[slot] = true;
                self.line(format_args!("if ({address} < params[{}]) atomic_fetch_add_explicit(&uav{slot}[{address}], {value}, memory_order_relaxed); else atomic_store_explicit(fault, 1u, memory_order_relaxed);", 9 + slot));
            }
            Instruction::DataShareWrite {
                addr,
                data0,
                offset: 0,
            } => {
                if !disjoint_lds_write(code, index, addr) {
                    return Err(self.error(
                        "guest LDS write must use a proven disjoint local-lane byte address",
                    ));
                }
                let address = self.vread(addr)?;
                let value = self.vread(data0)?;
                self.lds_access()?;
                self.line(format_args!(
                    "atomic_store_explicit(&lds[{address} / 4u], {value}, memory_order_relaxed);"
                ));
            }
            Instruction::DataShareRead { dst, addr, offset } => {
                let address = self.vread(addr)?;
                self.vwrite(dst, Register::PendingLds)?;
                self.lds_access()?;
                self.line(format_args!("{{ ulong byte = ulong({address}) + {offset}u; if (byte < 1024ul && (byte & 3ul) == 0ul) v[{dst}] = atomic_load_explicit(&lds[byte / 4ul], memory_order_relaxed); else {{ v[{dst}] = 0; atomic_store_explicit(fault, 1u, memory_order_relaxed); }} }}"));
            }
            Instruction::DataShareAtomicAdd {
                addr,
                data0,
                offset,
            } => {
                let address = self.vread(addr)?;
                let value = self.vread(data0)?;
                self.lds_access()?;
                self.line(format_args!("{{ ulong byte = ulong({address}) + {offset}u; if (byte < 1024ul && (byte & 3ul) == 0ul) atomic_fetch_add_explicit(&lds[byte / 4ul], {value}, memory_order_relaxed); else atomic_store_explicit(fault, 1u, memory_order_relaxed); }}"));
            }
            Instruction::WaitLoad => {
                for register in &mut self.vector {
                    if *register == Register::Pending {
                        *register = Register::Ready;
                    }
                }
            }
            Instruction::WaitScalarLoad => {
                for register in &mut self.scalar {
                    if *register == Register::Pending {
                        *register = Register::Ready;
                    }
                }
                for register in &mut self.vector {
                    if *register == Register::PendingLds {
                        *register = Register::Ready;
                    }
                }
                self.lds_pending = false;
            }
            Instruction::WaitStore => self.store_pending.fill(false),
            Instruction::Barrier => {
                self.complete_waits()?;
                self.lds_needs_barrier = false;
                self.line("threadgroup_barrier(mem_flags::mem_threadgroup);");
            }
            Instruction::EndProgram if index + 1 == code.len() => self.complete_waits()?,
            _ => return Err(self.error("unsupported instruction in guest compute ABI")),
        }
        Ok(())
    }
}

fn disjoint_lds_write(code: &[DecodedInstruction], index: usize, addr: u8) -> bool {
    let Some(previous) = index.checked_sub(1) else {
        return false;
    };
    match code[previous].instruction {
        Instruction::VectorAlu {
            op: VectorAluOp::LshlrevB32,
            dst,
            src0: VectorSource::Register(shift),
            src1: 1,
        } => {
            dst == addr
                && previous.checked_sub(1).is_some_and(|before| {
                    code[before].instruction
                        == Instruction::MoveB32 {
                            dst: shift,
                            src: VectorSource::Immediate(2),
                        }
                })
        }
        _ => false,
    }
}

pub fn compile_guest_compute(arch: Architecture, bytes: &[u8]) -> Result<GuestComputeShader> {
    let code = decode_fixture(arch, bytes)?;
    compile_decoded(&code)
}

fn compile_decoded(code: &[DecodedInstruction]) -> Result<GuestComputeShader> {
    let uniform_loop = find_loop(code)?;
    if !matches!(
        code.last().map(|i| i.instruction),
        Some(Instruction::EndProgram)
    ) {
        return Err(reject(0, "guest compute shader must end in s_endpgm"));
    }
    let mut msl = String::from("#include <metal_stdlib>\nusing namespace metal;\n");
    writeln!(
        msl,
        "kernel void {ENTRY_POINT}(device const uint* cbv [[buffer(0)]],"
    )
    .unwrap();
    for slot in 0..4 {
        writeln!(
            msl,
            "    device const uint* srv{slot} [[buffer({})]],",
            1 + slot
        )
        .unwrap();
    }
    for slot in 0..4 {
        writeln!(
            msl,
            "    device atomic_uint* uav{slot} [[buffer({})]],",
            5 + slot
        )
        .unwrap();
    }
    msl.push_str("    device const uint* params [[buffer(9)]], device atomic_uint* fault [[buffer(10)]],\n    uint3 group [[threadgroup_position_in_grid]], uint lane [[thread_index_in_threadgroup]]) {\n    uint v[256]; uint s[106];\n    v[2] = group.x + params[0] * (group.y + params[1] * group.z);\n    v[1] = lane; v[0] = v[2] * params[3] + lane;\n    threadgroup atomic_uint lds[256];\n    for (uint i = lane; i < 256; i += params[3]) atomic_store_explicit(&lds[i], 0u, memory_order_relaxed);\n    threadgroup_barrier(mem_flags::mem_threadgroup);\n");
    let mut compiler = Compiler {
        shader: GuestComputeShader {
            msl,
            cbv_words: 0,
            srv: [false; 4],
            uav: [false; 4],
            loop_count_words: Vec::new(),
        },
        vector: [Register::Uninitialized; 256],
        scalar: [Register::Uninitialized; 106],
        uav_access: [UavAccess::Unused; 4],
        store_pending: [false; 4],
        lds_pending: false,
        lds_needs_barrier: false,
        offset: 0,
    };
    compiler.vector[..3].fill(Register::Ready);

    for (index, decoded) in code.iter().enumerate() {
        compiler.offset = decoded.offset;
        if let Some(loop_info) = uniform_loop {
            if index == loop_info.header {
                compiler.complete_waits()?;
                if compiler.lds_needs_barrier {
                    return Err(compiler.error("guest loop header requires completed LDS barrier"));
                }
                let counter = loop_info.counter;
                compiler.sread(counter)?;
                compiler.shader.loop_count_words.push(0);
                compiler.line(format_args!("if (s[{counter}] < 1u || s[{counter}] > 64u) {{ atomic_store_explicit(fault, 1u, memory_order_relaxed); s[{counter}] = 1u; }}"));
                compiler.line("do {");
            }
            if (loop_info.header..loop_info.latch - 2).contains(&index) {
                // An LDS address proof must be executed on every iteration.
                if matches!(decoded.instruction, Instruction::DataShareWrite { .. })
                    && index < loop_info.header + 2
                {
                    return Err(
                        compiler.error("guest loop LDS address proof must occur within loop")
                    );
                }
            }
            if index == loop_info.latch - 1 {
                // The compare is fused into the structured loop latch.
                continue;
            }
            if index == loop_info.latch {
                compiler.complete_waits()?;
                if compiler.lds_needs_barrier {
                    return Err(compiler.error("guest loop latch requires completed LDS barrier"));
                }
                compiler.line(format_args!("}} while (s[{}] != 0u);", loop_info.counter));
                continue;
            }
        }
        compiler.instruction(code, index)?;
    }
    compiler.line("}");
    Ok(compiler.shader)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verify_instructions(instructions: &[Instruction]) -> Result<GuestComputeShader> {
        let decoded: Vec<_> = instructions
            .iter()
            .copied()
            .enumerate()
            .map(|(index, instruction)| DecodedInstruction {
                offset: index * 4,
                byte_len: 4,
                instruction,
            })
            .collect();
        compile_decoded(&decoded)
    }

    #[test]
    fn compiles_guest_dispatch_witness() {
        let shader = compile_guest_compute(
            Architecture::Gfx1030,
            include_bytes!("../../../fixtures/rdna2/guest-compute-dispatch.bin"),
        )
        .unwrap();
        assert_eq!(shader.srv, [true; 4]);
        assert_eq!(shader.uav, [true; 4]);
        assert_eq!(shader.cbv_words, 1);
        assert_eq!(shader.loop_count_words, vec![0]);
        assert!(shader.msl.contains("while (s[36] != 0u)"));
        assert!(shader.msl.contains("atomic_fetch_add_explicit"));
    }

    #[test]
    fn scalar_wait_does_not_complete_vector_load() {
        let code = [
            Instruction::BufferLoad {
                data: 3,
                index: 0,
                resource: 0,
                width: BufferLoadWidth::Dword,
            },
            Instruction::DataShareRead {
                dst: 4,
                addr: 1,
                offset: 0,
            },
            Instruction::WaitScalarLoad,
            Instruction::MoveB32 {
                dst: 5,
                src: VectorSource::Register(3),
            },
            Instruction::WaitLoad,
            Instruction::EndProgram,
        ];
        assert!(verify_instructions(&code).is_err());
        let mut code = code;
        code[3] = Instruction::MoveB32 {
            dst: 5,
            src: VectorSource::Register(4),
        };
        assert!(verify_instructions(&code).is_ok());
    }

    #[test]
    fn refuses_lds_access_without_barrier_or_disjoint_write_proof() {
        let read = Instruction::DataShareRead {
            dst: 3,
            addr: 1,
            offset: 0,
        };
        assert!(
            verify_instructions(&[
                read,
                Instruction::WaitScalarLoad,
                read,
                Instruction::WaitScalarLoad,
                Instruction::EndProgram,
            ])
            .is_err()
        );
        assert!(
            verify_instructions(&[
                Instruction::DataShareWrite {
                    addr: 1,
                    data0: 0,
                    offset: 0
                },
                Instruction::WaitScalarLoad,
                Instruction::EndProgram,
            ])
            .is_err()
        );
    }

    #[test]
    fn refuses_uav_read_and_write_alias() {
        assert!(
            verify_instructions(&[
                Instruction::BufferLoad {
                    data: 3,
                    index: 0,
                    resource: 16,
                    width: BufferLoadWidth::Dword
                },
                Instruction::WaitLoad,
                Instruction::BufferStore {
                    data: 3,
                    index: 0,
                    resource: 16,
                    width: BufferStoreWidth::Dword
                },
                Instruction::WaitStore,
                Instruction::EndProgram,
            ])
            .is_err()
        );
    }

    #[test]
    fn rejects_unbounded_loop_and_reserved_register_write() {
        let code = [
            Instruction::ScalarUnary {
                op: ScalarUnaryOp::MovB32,
                dst: 36,
                src: ScalarSource::Immediate(2),
            },
            Instruction::MoveB32 {
                dst: 3,
                src: VectorSource::Register(0),
            },
            Instruction::ScalarAlu {
                op: ScalarAluOp::SubU32,
                dst: 36,
                src0: ScalarSource::Register(36),
                src1: ScalarSource::Immediate(1),
            },
            Instruction::ScalarCompare {
                op: ScalarCompareOp::CmpEqU32,
                src0: ScalarSource::Register(36),
                src1: ScalarSource::Immediate(0),
            },
            Instruction::BranchSccZero { target: 4 },
            Instruction::EndProgram,
        ];
        assert!(verify_instructions(&code).is_err());
        assert!(
            verify_instructions(&[
                Instruction::MoveB32 {
                    dst: 0,
                    src: VectorSource::Immediate(1)
                },
                Instruction::EndProgram,
            ])
            .is_err()
        );
    }

    #[test]
    fn permits_disjoint_lds_write_after_proven_local_address() {
        let code = [
            Instruction::MoveB32 {
                dst: 3,
                src: VectorSource::Immediate(2),
            },
            Instruction::VectorAlu {
                op: VectorAluOp::LshlrevB32,
                dst: 3,
                src0: VectorSource::Register(3),
                src1: 1,
            },
            Instruction::DataShareWrite {
                addr: 3,
                data0: 0,
                offset: 0,
            },
            Instruction::WaitScalarLoad,
            Instruction::Barrier,
            Instruction::DataShareRead {
                dst: 4,
                addr: 3,
                offset: 0,
            },
            Instruction::WaitScalarLoad,
            Instruction::EndProgram,
        ];
        assert!(verify_instructions(&code).is_ok());
    }

    #[test]
    fn rejects_divergent_control_and_empty_streams() {
        assert!(
            verify_instructions(&[
                Instruction::BranchExecZero { target: 4 },
                Instruction::EndProgram,
            ])
            .is_err()
        );
        assert!(compile_guest_compute(Architecture::Gfx1030, &[]).is_err());
    }
}

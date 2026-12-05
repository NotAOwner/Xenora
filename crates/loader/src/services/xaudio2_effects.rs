// SPDX-License-Identifier: GPL-3.0-or-later

//! The guest objects of the built-in effects and the effect chains a guest
//! describes.
//!
//! CreateAudioVolumeMeter and CreateAudioReverb are the xaudio2_9.dll exports
//! behind the inline XAudio2CreateVolumeMeter and XAudio2CreateReverb
//! functions of the public headers. The objects implement IUnknown only. An
//! effect chain accepts nothing but these objects: an effect that a guest
//! implements itself is refused.

use super::xaudio2::{
    E_NOINTERFACE, IID_IUNKNOWN, Method, XAudio2, fault, read_guid, read_struct, write_pointer,
};
use crate::cpu::{CpuState, ExitReason};
use crate::imports::Win64Args;
use crate::memory::GuestMemory;
use crate::services::ServicesState;
use xenora_xaudio2::hresult::{E_OUTOFMEMORY, E_POINTER, S_OK, XAUDIO2_E_INVALID_CALL};
use xenora_xaudio2::{
    EffectDescriptor, EffectId, EffectKind, EffectReadout, Error, MAX_EFFECTS_PER_VOICE,
    ReverbParameters, VoiceId,
};

/// The IUnknown methods of an effect object.
pub(crate) const EFFECT_METHODS: [(&str, Method); 3] = [
    ("AudioEffect.QueryInterface", query_interface),
    ("AudioEffect.AddRef", add_ref),
    ("AudioEffect.Release", release),
];

/// The size of the packed XAUDIO2FX_VOLUMEMETER_LEVELS structure.
const LEVELS_SIZE: usize = 20;
/// The size of one packed XAUDIO2_EFFECT_DESCRIPTOR.
const DESCRIPTOR_SIZE: usize = 16;

/// Creates a built-in effect object and hands the guest its pointer.
pub(crate) fn create_effect(
    state: &ServicesState,
    memory: &mut GuestMemory,
    out: u64,
    kind: EffectKind,
) -> u64 {
    let mut audio = state.xaudio2();
    if out == 0 || !write_pointer(memory, out, 0) {
        audio.diagnostics.pointer += 1;
        return E_POINTER as u64;
    }
    let effect = match audio.runtime.create_effect(kind) {
        Ok(effect) => effect,
        Err(error) => return error.hresult() as u64,
    };
    let vtable = audio.effect_vtable;
    let Some(address) = audio.allocate(memory, &vtable) else {
        let _ = audio.runtime.release_effect(effect);
        return E_OUTOFMEMORY as u64;
    };
    if !write_pointer(memory, out, address) {
        audio.free(memory, address);
        let _ = audio.runtime.release_effect(effect);
        audio.diagnostics.pointer += 1;
        return E_POINTER as u64;
    }
    audio.effects.insert(address, effect);
    S_OK as u64
}

impl XAudio2 {
    /// The COM reference count of an effect: the references of the guest and
    /// the one a voice holds while the effect is in its chain.
    fn effect_count(&self, effect: EffectId) -> u64 {
        let held = self.runtime.effect_references(effect).unwrap_or(0);
        let chained = matches!(self.runtime.effect_voice(effect), Ok(Some(_)));
        u64::from(held) + u64::from(chained)
    }

    /// Frees the objects of effects that no reference and no chain holds.
    pub(crate) fn sweep_effects(&mut self, memory: &mut GuestMemory) {
        let gone: Vec<u64> = self
            .effects
            .iter()
            .filter(|(_, effect)| self.runtime.effect_references(**effect).is_err())
            .map(|(address, _)| *address)
            .collect();
        for address in gone {
            self.effects.remove(&address);
            self.free(memory, address);
        }
    }

    /// Reads a packed XAUDIO2_EFFECT_CHAIN and resolves each effect object.
    pub(crate) fn read_effect_chain(
        &self,
        memory: &GuestMemory,
        address: u64,
    ) -> Result<Option<Vec<EffectDescriptor>>, Error> {
        if address == 0 {
            return Ok(None);
        }
        let chain =
            read_struct::<12>(memory, address).ok_or(Error::Pointer("invalid effect chain"))?;
        let count = u32::from_le_bytes(chain[..4].try_into().expect("four bytes")) as usize;
        let descriptors = u64::from_le_bytes(chain[4..].try_into().expect("eight bytes"));
        if count == 0 || count > MAX_EFFECTS_PER_VOICE {
            return Err(Error::InvalidArg("the effect count is out of range"));
        }
        if descriptors == 0 {
            return Err(Error::Pointer("null effect descriptors"));
        }
        let mut bytes = vec![0; count * DESCRIPTOR_SIZE];
        memory
            .read_bytes(descriptors, &mut bytes)
            .map_err(|_| Error::Pointer("invalid effect descriptors"))?;
        bytes
            .as_chunks::<DESCRIPTOR_SIZE>()
            .0
            .iter()
            .map(|descriptor| {
                let object = u64::from_le_bytes(descriptor[..8].try_into().expect("eight bytes"));
                let word = |at: usize| {
                    u32::from_le_bytes(descriptor[at..at + 4].try_into().expect("four bytes"))
                };
                if object == 0 {
                    return Err(Error::InvalidArg("null effect"));
                }
                let Some(&effect) = self.effects.get(&object) else {
                    // A readable object that Xenora did not create would be
                    // an effect implemented by the guest.
                    return Err(match read_struct::<8>(memory, object) {
                        Some(_) => Error::NotImplemented("guest effects are not implemented"),
                        None => Error::Pointer("invalid effect object"),
                    });
                };
                Ok(EffectDescriptor {
                    effect,
                    initial_state: word(8) != 0,
                    output_channels: word(12),
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    /// Changes the settings of an effect from guest memory.
    pub(crate) fn set_effect_parameters(
        &mut self,
        memory: &GuestMemory,
        teb: u64,
        voice: VoiceId,
        (index, address, size, operation_set): (usize, u64, u32, u32),
    ) -> Result<(), Error> {
        if self.runtime.chain_effect_kind(voice, index)? != EffectKind::Reverb {
            return Err(Error::NotImplemented("the volume meter has no settings"));
        }
        if size as usize != ReverbParameters::SIZE {
            return Err(Error::InvalidArg("unexpected reverb parameter size"));
        }
        let bytes = read_struct::<{ ReverbParameters::SIZE }>(memory, address)
            .ok_or(Error::Pointer("invalid reverb parameters"))?;
        let parameters = ReverbParameters::parse(&bytes);
        self.operation_context(teb, |runtime| {
            runtime.set_reverb_parameters(voice, index, &parameters, operation_set)
        })
    }

    /// Writes what an effect reports into guest memory. Nothing is written
    /// unless every destination is writable.
    pub(crate) fn get_effect_parameters(
        &self,
        memory: &mut GuestMemory,
        voice: VoiceId,
        index: usize,
        address: u64,
        size: u32,
    ) -> Result<(), Error> {
        let unwritable = Error::Pointer("effect parameters are not writable");
        match self.runtime.effect_readout(voice, index)? {
            EffectReadout::Reverb(parameters) => {
                if size as usize != ReverbParameters::SIZE {
                    return Err(Error::InvalidArg("unexpected reverb parameter size"));
                }
                if address == 0 {
                    return Err(unwritable);
                }
                memory
                    .write_bytes(address, &parameters.encode())
                    .map_err(|_| unwritable)
            }
            EffectReadout::VolumeMeter(levels) => {
                if size as usize != LEVELS_SIZE {
                    return Err(Error::InvalidArg("unexpected volume meter level size"));
                }
                let request = read_struct::<LEVELS_SIZE>(memory, address)
                    .ok_or(Error::Pointer("invalid volume meter levels"))?;
                let peak = u64::from_le_bytes(request[..8].try_into().expect("eight bytes"));
                let rms = u64::from_le_bytes(request[8..16].try_into().expect("eight bytes"));
                let channels = u32::from_le_bytes(request[16..].try_into().expect("four bytes"));
                if channels as usize != levels.peak.len() || (peak == 0 && rms == 0) {
                    return Err(Error::InvalidArg("the level arrays do not match the voice"));
                }
                let requested = [(peak, levels.peak), (rms, levels.rms)];
                for (target, values) in &requested {
                    if *target != 0 && memory.check_write(*target, values.len() * 4).is_err() {
                        return Err(unwritable);
                    }
                }
                for (target, values) in requested {
                    if target == 0 {
                        continue;
                    }
                    let bytes: Vec<u8> = values
                        .iter()
                        .flat_map(|value| value.to_le_bytes())
                        .collect();
                    memory.write_bytes(target, &bytes).map_err(|_| unwritable)?;
                }
                Ok(())
            }
        }
    }
}

/// IUnknown::QueryInterface of an effect object.
fn query_interface(
    state: &ServicesState,
    memory: &mut GuestMemory,
    args: &Win64Args,
    _cpu: &CpuState,
) -> Result<u64, ExitReason> {
    let this = args.rcx;
    let out = args.r8;
    if out == 0 || !write_pointer(memory, out, 0) {
        return Ok(E_POINTER as u64);
    }
    let Some(iid) = read_guid(memory, args.rdx) else {
        return Ok(E_POINTER as u64);
    };
    let mut audio = state.xaudio2();
    let Some(&effect) = audio.effects.get(&this) else {
        audio.diagnostics.invalid_call += 1;
        return Ok(XAUDIO2_E_INVALID_CALL as u64);
    };
    // The processing interfaces of an effect are not exposed to the guest.
    if iid != IID_IUNKNOWN {
        return Ok(E_NOINTERFACE as u64);
    }
    if let Err(error) = audio.runtime.add_effect_reference(effect) {
        return Ok(error.hresult() as u64);
    }
    memory.write_u64(out, this).map_err(fault)?;
    Ok(S_OK as u64)
}

/// IUnknown::AddRef of an effect object.
fn add_ref(
    state: &ServicesState,
    _memory: &mut GuestMemory,
    args: &Win64Args,
    _cpu: &CpuState,
) -> Result<u64, ExitReason> {
    let mut audio = state.xaudio2();
    let Some(&effect) = audio.effects.get(&args.rcx) else {
        audio.diagnostics.invalid_call += 1;
        return Ok(0);
    };
    if audio.runtime.add_effect_reference(effect).is_err() {
        audio.diagnostics.invalid_call += 1;
    }
    Ok(audio.effect_count(effect))
}

/// IUnknown::Release of an effect object.
fn release(
    state: &ServicesState,
    memory: &mut GuestMemory,
    args: &Win64Args,
    _cpu: &CpuState,
) -> Result<u64, ExitReason> {
    let mut audio = state.xaudio2();
    let Some(&effect) = audio.effects.get(&args.rcx) else {
        audio.diagnostics.invalid_call += 1;
        return Ok(0);
    };
    // Releasing more often than referencing leaves the chain's hold alone.
    if audio.runtime.release_effect(effect).is_err() {
        audio.diagnostics.invalid_call += 1;
    }
    let count = audio.effect_count(effect);
    audio.sweep_effects(memory);
    Ok(count)
}

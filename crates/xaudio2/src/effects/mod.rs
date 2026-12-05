// SPDX-License-Identifier: GPL-3.0-or-later

//! The built-in effects and the effect chains of voices.
//!
//! Only the volume meter and the reverb of this module exist. A chain never
//! holds code that a guest supplies.

mod meter;
mod reverb;

pub use meter::MeterLevels;
pub use reverb::ReverbParameters;

use crate::engine::EngineId;
use crate::hresult::Error;
use crate::operations::Operation;
use crate::runtime::Runtime;
use crate::voice::{VoiceId, VoiceKind};
use meter::Meter;
use reverb::Reverb;

/// Largest number of effects in the chain of one voice.
pub const MAX_EFFECTS_PER_VOICE: usize = 16;

/// Largest number of live effect instances in one runtime.
pub const MAX_EFFECT_INSTANCES: usize = 128;

/// A handle to an effect instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EffectId {
    slot: u32,
    generation: u32,
}

/// The built-in effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectKind {
    /// Measures the peak and root mean square level of every channel.
    VolumeMeter,
    /// Adds a synthetic room response.
    Reverb,
}

/// One entry of an effect chain, as in XAUDIO2_EFFECT_DESCRIPTOR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectDescriptor {
    /// The effect instance.
    pub effect: EffectId,
    /// Whether the effect starts enabled.
    pub initial_state: bool,
    /// The number of channels the effect produces.
    pub output_channels: u32,
}

/// What GetEffectParameters reports for one effect.
#[derive(Debug, Clone, PartialEq)]
pub enum EffectReadout {
    /// The levels a volume meter measured.
    VolumeMeter(MeterLevels),
    /// The committed settings of a reverb.
    Reverb(ReverbParameters),
}

/// One effect instance. It lives while the caller holds a reference or a voice
/// holds it in its chain.
pub(crate) struct Effect {
    kind: EffectKind,
    references: u32,
    attached: Option<VoiceId>,
    /// The settings of a reverb while no chain holds it.
    parameters: ReverbParameters,
}

/// One effect in the chain of a voice, with its processing memory.
#[derive(Clone)]
pub(crate) struct ChainSlot {
    effect: EffectId,
    pub kind: EffectKind,
    pub enabled: bool,
    pub input: usize,
    pub output: usize,
    pub parameters: ReverbParameters,
    meter: Meter,
    /// Allocated when the reverb first processes audio.
    reverb: Option<Box<Reverb>>,
}

impl ChainSlot {
    /// Forgets the processing memory.
    pub fn reset(&mut self) {
        self.meter = Meter::default();
        self.reverb = None;
    }

    /// Whether processing silence could still change what the effect reports
    /// or produces.
    pub fn is_ringing(&self) -> bool {
        self.enabled
            && (self.meter.is_ringing()
                || self
                    .reverb
                    .as_ref()
                    .is_some_and(|reverb| reverb.is_ringing()))
    }
}

/// Runs the enabled effects of a chain over interleaved frames.
pub(crate) fn process_chain(
    chain: &mut [ChainSlot],
    mut signal: Vec<f64>,
    rate: u32,
    pass: Option<u64>,
) -> Result<Vec<f64>, Error> {
    for slot in chain.iter_mut().filter(|slot| slot.enabled) {
        match slot.kind {
            EffectKind::VolumeMeter => slot.meter.process(&signal, slot.input, pass)?,
            EffectKind::Reverb => {
                if !slot
                    .reverb
                    .as_ref()
                    .is_some_and(|reverb| reverb.matches(rate, slot.input, slot.output))
                {
                    slot.reverb = Some(Box::new(Reverb::new(rate, slot.input, slot.output)));
                }
                let reverb = slot.reverb.as_mut().expect("allocated reverb");
                signal = reverb.process(&slot.parameters, &signal)?;
            }
        }
    }
    Ok(signal)
}

/// Whether the reverb of a chain runs at this processing rate.
pub(crate) fn chain_supports_rate(chain: &[ChainSlot], rate: u32) -> bool {
    reverb::supports_rate(rate) || chain.iter().all(|slot| slot.kind != EffectKind::Reverb)
}

impl Runtime {
    fn effect(&self, effect: EffectId) -> Result<&Effect, Error> {
        self.effects
            .get(effect.slot, effect.generation)
            .ok_or(Error::InvalidCall("the effect handle is no longer valid"))
    }

    fn effect_mut(&mut self, effect: EffectId) -> Result<&mut Effect, Error> {
        self.effects
            .get_mut(effect.slot, effect.generation)
            .ok_or(Error::InvalidCall("the effect handle is no longer valid"))
    }

    /// Creates a built-in effect with one reference held by the caller.
    pub fn create_effect(&mut self, kind: EffectKind) -> Result<EffectId, Error> {
        if self.effects.live() >= MAX_EFFECT_INSTANCES {
            return Err(Error::OutOfMemory("the effect limit is reached"));
        }
        let (slot, generation) = self.effects.insert(Effect {
            kind,
            references: 1,
            attached: None,
            parameters: ReverbParameters::default(),
        });
        Ok(EffectId { slot, generation })
    }

    /// Adds a caller reference and returns the new count.
    pub fn add_effect_reference(&mut self, effect: EffectId) -> Result<u32, Error> {
        let state = self.effect_mut(effect)?;
        state.references = state.references.saturating_add(1);
        Ok(state.references)
    }

    /// Drops a caller reference and returns the new count. An effect without
    /// references is destroyed once no chain holds it.
    pub fn release_effect(&mut self, effect: EffectId) -> Result<u32, Error> {
        let state = self.effect_mut(effect)?;
        state.references = state
            .references
            .checked_sub(1)
            .ok_or(Error::InvalidCall("the effect has no caller reference"))?;
        let references = state.references;
        self.collect_effect(effect);
        Ok(references)
    }

    /// The number of references the caller holds on a live effect.
    pub fn effect_references(&self, effect: EffectId) -> Result<u32, Error> {
        Ok(self.effect(effect)?.references)
    }

    /// The kind of a live effect.
    pub fn effect_kind(&self, effect: EffectId) -> Result<EffectKind, Error> {
        Ok(self.effect(effect)?.kind)
    }

    /// The voice whose chain holds a live effect.
    pub fn effect_voice(&self, effect: EffectId) -> Result<Option<VoiceId>, Error> {
        Ok(self.effect(effect)?.attached)
    }

    fn collect_effect(&mut self, effect: EffectId) {
        if self
            .effect(effect)
            .is_ok_and(|state| state.references == 0 && state.attached.is_none())
        {
            self.effects.remove(effect.slot);
        }
    }

    /// Checks a chain against a voice and returns the channel count it
    /// produces. `voice` is absent while the voice is being created.
    pub(crate) fn validate_chain(
        &self,
        voice: Option<VoiceId>,
        chain: &[EffectDescriptor],
        input_channels: u32,
        rate: u32,
    ) -> Result<u32, Error> {
        if chain.is_empty() || chain.len() > MAX_EFFECTS_PER_VOICE {
            return Err(Error::InvalidArg("the effect count is out of range"));
        }
        let mut channels = input_channels;
        for (index, descriptor) in chain.iter().enumerate() {
            let effect = self.effect(descriptor.effect)?;
            if effect.attached.is_some_and(|holder| Some(holder) != voice)
                || chain[..index]
                    .iter()
                    .any(|earlier| earlier.effect == descriptor.effect)
            {
                return Err(Error::InvalidCall(
                    "an effect instance processes one stream of one voice",
                ));
            }
            let output = descriptor.output_channels;
            let compatible = match effect.kind {
                EffectKind::VolumeMeter => output == channels,
                EffectKind::Reverb => {
                    reverb::supports(channels, output) && reverb::supports_rate(rate)
                }
            };
            // A disabled effect passes its input through.
            if !compatible || (!descriptor.initial_state && output != channels) {
                return Err(Error::InvalidArg(
                    "an effect does not accept the format at its position",
                ));
            }
            channels = output;
        }
        Ok(channels)
    }

    /// Detaches the chain a voice held, keeping the settings in the instances.
    pub(crate) fn retire_chain(&mut self, chain: Vec<ChainSlot>) {
        for slot in &chain {
            if let Ok(effect) = self.effect_mut(slot.effect) {
                effect.parameters = slot.parameters;
                effect.attached = None;
            }
        }
        for slot in chain {
            self.collect_effect(slot.effect);
        }
    }

    /// Replaces the chain of a voice with an already validated one.
    pub(crate) fn install_chain(
        &mut self,
        voice: VoiceId,
        chain: &[EffectDescriptor],
    ) -> Result<(), Error> {
        let mut input = self.voice_format(voice)?.0 as usize;
        let previous = std::mem::take(&mut self.voice_mut(voice)?.effects);
        for slot in &previous {
            let effect = self.effect_mut(slot.effect)?;
            effect.parameters = slot.parameters;
            effect.attached = None;
        }
        let mut slots = Vec::with_capacity(chain.len());
        for descriptor in chain {
            let effect = self.effect_mut(descriptor.effect)?;
            effect.attached = Some(voice);
            let output = descriptor.output_channels as usize;
            slots.push(ChainSlot {
                effect: descriptor.effect,
                kind: effect.kind,
                enabled: descriptor.initial_state,
                input,
                output,
                parameters: effect.parameters,
                meter: Meter::default(),
                reverb: None,
            });
            input = output;
        }
        self.voice_mut(voice)?.effects = slots;
        for slot in previous {
            self.collect_effect(slot.effect);
        }
        Ok(())
    }

    /// Replaces the effect chain of a voice, or removes it. The new chain
    /// must produce the channel count fixed when the voice was created.
    pub fn set_effect_chain(
        &mut self,
        voice: VoiceId,
        chain: Option<&[EffectDescriptor]>,
    ) -> Result<(), Error> {
        let state = self.voice(voice)?;
        if self.callback_operation_context {
            return Err(Error::InvalidCall(
                "effect chains cannot change inside a callback",
            ));
        }
        if self.has_pending(state.engine, |operation| operation.is_effect_for(voice)) {
            return Err(Error::InvalidCall(
                "commit pending effect operations before changing the chain",
            ));
        }
        let output = state.output_channels;
        let input = self.voice_format(voice)?.0;
        let produced = match chain {
            Some(chain) => {
                self.validate_chain(Some(voice), chain, input, self.processing_rate(voice)?)?
            }
            None => input,
        };
        if produced != output {
            return Err(Error::InvalidArg(
                "the output channel count of a voice is fixed when it is created",
            ));
        }
        self.install_chain(voice, chain.unwrap_or_default())
    }

    /// Whether any deferred operation of an engine matches.
    pub(crate) fn has_pending(
        &self,
        engine: EngineId,
        matches: impl Fn(&Operation) -> bool,
    ) -> bool {
        self.engines
            .get(engine.slot(), engine.generation())
            .is_some_and(|state| {
                state
                    .pending
                    .iter()
                    .map(|(_, operation)| operation)
                    .chain(&state.next_pass)
                    .any(matches)
            })
    }

    /// The sample rate a voice processes its filters and effects at.
    pub(crate) fn processing_rate(&self, voice: VoiceId) -> Result<u32, Error> {
        let state = self.voice(voice)?;
        match &state.kind {
            VoiceKind::Source(_) => self.output_rate(state),
            _ => Ok(self.voice_format(voice)?.1),
        }
    }

    fn chain_slot(&self, voice: VoiceId, index: usize) -> Result<&ChainSlot, Error> {
        self.voice(voice)?
            .effects
            .get(index)
            .ok_or(Error::InvalidCall("the effect index is out of range"))
    }

    /// The number of effects in the chain of a voice.
    pub fn effect_chain_length(&self, voice: VoiceId) -> Result<usize, Error> {
        Ok(self.voice(voice)?.effects.len())
    }

    /// The kind of one effect in the chain of a voice.
    pub fn chain_effect_kind(&self, voice: VoiceId, index: usize) -> Result<EffectKind, Error> {
        Ok(self.chain_slot(voice, index)?.kind)
    }

    /// Whether one effect in the chain of a voice is enabled.
    pub fn effect_enabled(&self, voice: VoiceId, index: usize) -> Result<bool, Error> {
        Ok(self.chain_slot(voice, index)?.enabled)
    }

    /// Enables one effect, immediately or as part of an operation set.
    pub fn enable_effect(
        &mut self,
        voice: VoiceId,
        index: usize,
        operation_set: u32,
    ) -> Result<(), Error> {
        self.schedule(Operation::EffectEnable(voice, index, true), operation_set)
    }

    /// Disables one effect and discards its processing memory. An effect that
    /// changes the channel count cannot be disabled.
    pub fn disable_effect(
        &mut self,
        voice: VoiceId,
        index: usize,
        operation_set: u32,
    ) -> Result<(), Error> {
        self.schedule(Operation::EffectEnable(voice, index, false), operation_set)
    }

    /// Changes the settings of a reverb in the chain of a voice.
    pub fn set_reverb_parameters(
        &mut self,
        voice: VoiceId,
        index: usize,
        parameters: &ReverbParameters,
        operation_set: u32,
    ) -> Result<(), Error> {
        self.schedule(
            Operation::Reverb(voice, index, Box::new(*parameters)),
            operation_set,
        )
    }

    /// What one effect in the chain of a voice currently reports.
    pub fn effect_readout(&self, voice: VoiceId, index: usize) -> Result<EffectReadout, Error> {
        let slot = self.chain_slot(voice, index)?;
        Ok(match slot.kind {
            EffectKind::VolumeMeter => EffectReadout::VolumeMeter(slot.meter.levels(slot.input)),
            EffectKind::Reverb => EffectReadout::Reverb(slot.parameters),
        })
    }
}

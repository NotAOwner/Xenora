// SPDX-License-Identifier: GPL-3.0-or-later

//! Voice handles and the state a source voice keeps while it plays.
//!
//! The module holds the model of one voice: the mastering voice that carries
//! the format of an engine, and the source voice that owns the buffer queue
//! and the fixed sample clock.

use std::collections::VecDeque;

use crate::buffer::{BufferDesc, Event};
use crate::consts::{XAUDIO2_END_OF_STREAM, XAUDIO2_LOOP_INFINITE};
use crate::effects::ChainSlot;
use crate::engine::EngineId;
use crate::filter::Filter;
use crate::format::WaveFormat;
use crate::hresult::Error;
use crate::mixer::MixHistory;

/// One live voice.
pub(crate) struct Voice {
    /// What kind of voice this is.
    pub kind: VoiceKind,
    /// The engine the voice belongs to.
    pub engine: EngineId,
    pub volume: f32,
    pub requested_volume: f32,
    /// Channels leaving the effect chain, fixed when the voice is created.
    pub output_channels: u32,
    /// The voice filter, present when the voice was created with one.
    pub filter: Option<Filter>,
    /// The effect chain, in processing order.
    pub effects: Vec<ChainSlot>,
    pub channel_volumes: Vec<f32>,
    pub requested_channel_volumes: Vec<f32>,
    pub sends: Vec<Send>,
    pub mix_history: MixHistory,
}

impl Voice {
    pub(crate) fn new(kind: VoiceKind, engine: EngineId, channels: u32) -> Self {
        let channel_volumes = vec![1.0; channels as usize];
        Self {
            kind,
            engine,
            volume: 1.0,
            requested_volume: 1.0,
            output_channels: channels,
            filter: None,
            effects: Vec::new(),
            requested_channel_volumes: channel_volumes.clone(),
            channel_volumes,
            sends: Vec::new(),
            mix_history: MixHistory::default(),
        }
    }

    /// A working copy of the filters and effects, so that a failed render
    /// leaves their memory untouched. Voices without any have none.
    pub(crate) fn processing(&self) -> Option<Processing> {
        if self.filter.is_none()
            && self.effects.is_empty()
            && self.sends.iter().all(|send| send.filter.is_none())
        {
            return None;
        }
        Some(Processing {
            filter: self.filter.clone(),
            effects: self.effects.clone(),
            sends: self.sends.iter().map(|send| send.filter.clone()).collect(),
        })
    }

    pub(crate) fn commit_processing(&mut self, processing: Processing) {
        self.filter = processing.filter;
        self.effects = processing.effects;
        for (send, filter) in self.sends.iter_mut().zip(processing.sends) {
            send.filter = filter;
        }
    }

    /// Discards the memory of every filter and effect.
    pub(crate) fn reset_processing(&mut self) {
        let filters = self.filter.iter_mut().chain(
            self.sends
                .iter_mut()
                .filter_map(|send| send.filter.as_mut()),
        );
        for filter in filters {
            filter.reset();
        }
        for slot in &mut self.effects {
            slot.reset();
        }
    }

    /// Whether processing silence could still change an output or a level.
    pub(crate) fn has_tail(&self) -> bool {
        match &self.kind {
            VoiceKind::Source(source) if !source.started && !source.tails => return false,
            _ => {}
        }
        self.filter.as_ref().is_some_and(Filter::is_ringing)
            || self
                .sends
                .iter()
                .any(|send| send.filter.as_ref().is_some_and(Filter::is_ringing))
            || self.effects.iter().any(ChainSlot::is_ringing)
    }
}

/// The filters and effects of one voice.
pub(crate) struct Processing {
    pub filter: Option<Filter>,
    pub effects: Vec<ChainSlot>,
    /// One entry per send, in send order.
    pub sends: Vec<Option<Filter>>,
}

/// One output route, including its committed and requested matrix.
pub(crate) struct Send {
    pub destination: VoiceId,
    pub matrix: Vec<f32>,
    pub requested_matrix: Vec<f32>,
    /// The output filter, present when the send was created with one.
    pub filter: Option<Filter>,
}

/// A handle to a voice.
///
/// The handle is a slot number and a generation. Destroying a voice frees
/// its slot, and the next voice that takes the slot gets a new generation, so
/// a stale handle never names a live voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VoiceId {
    slot: u32,
    generation: u32,
}

impl VoiceId {
    /// Builds the handle of the voice in a slot with a generation.
    pub(crate) fn new(slot: u32, generation: u32) -> Self {
        VoiceId { slot, generation }
    }

    /// The slot the voice lives in.
    pub(crate) fn slot(&self) -> u32 {
        self.slot
    }

    /// The generation the voice has in its slot.
    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }
}

/// The three kinds of voice in the graph.
pub(crate) enum VoiceKind {
    /// The mastering voice of an engine.
    Mastering(MasteringState),
    /// A voice that receives and combines other voices.
    Submix(SubmixState),
    /// A source voice that plays buffers.
    Source(SourceState),
}

/// The state of a mastering voice.
pub(crate) struct MasteringState {
    /// The number of channels the engine mixes to.
    pub channels: u32,
    /// The sample rate the engine runs at.
    pub sample_rate: u32,
    /// The stream category the guest asked for.
    #[allow(dead_code)]
    pub stream_category: u32,
}

/// State of a submix voice, including its graph ordering.
pub(crate) struct SubmixState {
    pub channels: u32,
    pub sample_rate: u32,
    pub stage: u32,
}

/// The state of a source voice.
#[derive(Clone)]
pub(crate) struct SourceState {
    /// The wave format the voice plays.
    pub format: WaveFormat,
    /// The largest frequency ratio the voice accepts.
    pub max_frequency_ratio: f32,
    /// The current frequency ratio.
    pub frequency_ratio: f32,
    pub requested_frequency_ratio: f32,
    /// Whether the voice is playing.
    pub started: bool,
    /// Whether a stopped voice keeps processing its effects, as Stop with
    /// XAUDIO2_PLAY_TAILS asks.
    pub tails: bool,
    /// The number of samples the voice has played since the last stream end.
    pub samples_played: u64,
    /// Fractional progress retained by the synthetic engine clock.
    pub frame_remainder: u64,
    pub mix_phase: u64,
    pub mix_rate: u32,
    pub callbacks_enabled: bool,
    pub pending_advance: u32,
    /// Last input frame retained at a continuous buffer boundary for cubic SRC.
    pub previous_frame: Option<[f32; 6]>,
    /// The buffers the voice holds, the playing one first.
    pub queue: VecDeque<QueuedBuffer>,
}

/// One buffer waiting in the queue of a source voice.
#[derive(Clone)]
pub(crate) struct QueuedBuffer {
    /// The description the guest submitted.
    pub desc: BufferDesc,
    /// The frame after the last frame of the play region.
    pub play_end: u32,
    /// The first frame of the loop region.
    pub loop_begin: u32,
    /// The frame after the last frame of the loop region, when the buffer loops.
    pub loop_end: Option<u32>,
    /// The frame the voice plays next.
    pub cursor: u32,
    /// How many passes of the loop region the voice already made.
    pub loops_done: u32,
    /// Whether ExitLoop asked the voice not to loop this buffer again.
    pub exit_loop: bool,
    /// Whether the voice already reported the start of this buffer.
    pub notified_start: bool,
}

impl QueuedBuffer {
    /// Distance to the next callback-visible loop or buffer boundary.
    pub(crate) fn frames_to_boundary(&self) -> u32 {
        let boundary = self
            .loop_end
            .filter(|&end| self.loops_remaining() && self.cursor < end)
            .unwrap_or(self.play_end);
        boundary - self.cursor
    }

    /// Whether the voice may make another pass of the loop region.
    pub fn loops_remaining(&self) -> bool {
        if self.loop_end.is_none() || self.exit_loop {
            return false;
        }
        self.desc.loop_count == XAUDIO2_LOOP_INFINITE || self.loops_done < self.desc.loop_count
    }
}

/// Advances the sample clock of a source voice and reports what happened.
///
/// The clock only moves while the voice is playing. The voice jumps from one
/// boundary to the next instead of stepping frame by frame, so the cost is
/// proportional to the number of events, not the number of frames. The
/// boundary of the front buffer is the end of its loop region while loops
/// remain, and the end of its play region otherwise. Reaching a loop end
/// reports it and sends the cursor back to the start of the loop region;
/// reaching the play end reports a buffer end and drops the buffer, and a
/// buffer submitted with the end-of-stream flag then reports a stream end and
/// resets the sample count.
pub(crate) const MAX_PLAYBACK_EVENTS: usize = 65_536;

pub(crate) fn advance(state: &mut SourceState, frames: u32) -> Result<Vec<Event>, Error> {
    let mut staged = state.clone();
    let events = advance_bounded(&mut staged, frames, MAX_PLAYBACK_EVENTS)?;
    *state = staged;
    Ok(events)
}

/// Advance a staged source while respecting the caller's remaining event budget.
pub(crate) fn advance_bounded(
    state: &mut SourceState,
    frames: u32,
    budget: usize,
) -> Result<Vec<Event>, Error> {
    let mut events = Vec::new();
    let mut record = |event| {
        if events.len() == budget {
            Err(Error::OutOfMemory("the playback event budget is exhausted"))
        } else {
            events.push(event);
            Ok(())
        }
    };
    if !state.started {
        return Ok(events);
    }
    let mut remaining = frames;
    while remaining > 0 {
        let Some(buffer) = state.queue.front_mut() else {
            break;
        };
        let context = buffer.desc.context;
        if !buffer.notified_start {
            buffer.notified_start = true;
            record(Event::BufferStart { context })?;
        }
        // The cursor never passes the loop end while loops remain, and a buffer
        // at its play end has already left the queue, so the step is positive.
        let loop_target = buffer
            .loop_end
            .filter(|&end| buffer.loops_remaining() && buffer.cursor < end);
        let boundary = loop_target.unwrap_or(buffer.play_end);
        let step = remaining.min(boundary - buffer.cursor);
        buffer.cursor += step;
        state.samples_played = state.samples_played.saturating_add(u64::from(step));
        remaining -= step;
        if buffer.cursor != boundary {
            break;
        }
        if loop_target.is_some() {
            buffer.loops_done = buffer.loops_done.saturating_add(1);
            buffer.cursor = buffer.loop_begin;
            record(Event::LoopEnd { context })?;
            continue;
        }
        let end_of_stream = buffer.desc.flags & XAUDIO2_END_OF_STREAM != 0;
        state.queue.pop_front();
        state.previous_frame = None;
        record(Event::BufferEnd { context })?;
        if end_of_stream {
            record(Event::StreamEnd)?;
            state.samples_played = 0;
        }
    }
    if state.queue.is_empty() {
        state.frame_remainder = 0;
        state.previous_frame = None;
    }
    Ok(events)
}

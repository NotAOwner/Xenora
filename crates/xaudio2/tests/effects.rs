// SPDX-License-Identifier: GPL-3.0-or-later

//! Effect chains, the volume meter and the reverb. Expected levels and echo
//! times are computed from the documented definitions: the meter against the
//! analytic levels of a sine, the reverb against its documented delays, its
//! decay of 60 dB over the decay time and its scaling with the voice rate.

mod support;

use support::{BASE, RATE, Samples, engine, float32, render, sine, source};
use xenora_xaudio2::consts::{XAUDIO2_END_OF_STREAM, XAUDIO2_PLAY_TAILS};
use xenora_xaudio2::{
    EffectDescriptor, EffectId, EffectKind, EffectReadout, EngineId, Error, MAX_EFFECT_INSTANCES,
    MAX_EFFECTS_PER_VOICE, MeterLevels, ReverbParameters, Runtime, SendDescriptor, VoiceId,
};

fn on(effect: EffectId, output_channels: u32) -> EffectDescriptor {
    EffectDescriptor {
        effect,
        initial_state: true,
        output_channels,
    }
}

fn levels(rt: &Runtime, voice: VoiceId, index: usize) -> MeterLevels {
    match rt.effect_readout(voice, index).unwrap() {
        EffectReadout::VolumeMeter(levels) => levels,
        other => panic!("not a meter: {other:?}"),
    }
}

fn close(actual: f32, expected: f64) {
    assert!(
        (f64::from(actual) - expected).abs() < 2e-6,
        "{actual} against {expected}"
    );
}

/// Reflections only: a copy of the input after the reflections delay.
fn single_reflection(delay: u32) -> ReverbParameters {
    ReverbParameters {
        reflections_delay: delay,
        reverb_delay: 0,
        rear_delay: 0,
        early_diffusion: 0,
        reflections_gain: 0.0,
        reverb_gain: -100.0,
        disable_late_field: true,
        ..ReverbParameters::default()
    }
}

fn add_reverb(rt: &mut Runtime, voice: VoiceId, outputs: u32, settings: &ReverbParameters) {
    let reverb = rt.create_effect(EffectKind::Reverb).unwrap();
    rt.set_effect_chain(voice, Some(&[on(reverb, outputs)]))
        .unwrap();
    rt.release_effect(reverb).unwrap();
    rt.set_reverb_parameters(voice, 0, settings, 0).unwrap();
}

fn impulse(frames: usize) -> Vec<f32> {
    let mut samples = vec![0.0; frames];
    samples[0] = 1.0;
    samples
}

#[test]
fn the_meter_reads_the_peak_and_rms_of_a_sine() {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    // 48 samples per period, so one quantum holds ten whole periods and the
    // crest is a sample.
    let voice = source(&mut rt, engine, 0, &mut memory, &sine(1000.0, 0.5, 48), 255);
    let meter = rt.create_effect(EffectKind::VolumeMeter).unwrap();
    rt.set_effect_chain(voice, Some(&[on(meter, 1)])).unwrap();
    assert_eq!(levels(&rt, voice, 0).peak, [0.0]);
    rt.start(voice, 0, 0).unwrap();
    render(&mut rt, engine, &memory, 480);
    let measured = levels(&rt, voice, 0);
    close(measured.peak[0], 0.5);
    close(measured.rms[0], 0.5 / core::f64::consts::SQRT_2);
    // The chain sees the overall volume but not the channel volumes.
    rt.set_volume(voice, 0.5, 0).unwrap();
    rt.set_channel_volumes(voice, &[0.125], 0).unwrap();
    let output = render(&mut rt, engine, &memory, 480);
    close(levels(&rt, voice, 0).peak[0], 0.25);
    close(
        levels(&rt, voice, 0).rms[0],
        0.25 / core::f64::consts::SQRT_2,
    );
    assert!((output[12] - 0.25 * 0.125).abs() < 1e-7);
}

#[test]
fn the_meter_adds_up_the_segments_of_one_processing_pass() {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    // A loud first half and a silent second half of one quantum.
    let mut samples = vec![0.8; 240];
    samples.extend([0.0; 240]);
    let voice = source(&mut rt, engine, 0, &mut memory, &samples, 0);
    let meter = rt.create_effect(EffectKind::VolumeMeter).unwrap();
    rt.set_effect_chain(voice, Some(&[on(meter, 1)])).unwrap();
    rt.start(voice, 0, 0).unwrap();
    assert!(rt.begin_processing_pass(engine).unwrap());
    render(&mut rt, engine, &memory, 240);
    render(&mut rt, engine, &memory, 240);
    rt.end_processing_pass(engine).unwrap();
    let measured = levels(&rt, voice, 0);
    close(measured.peak[0], 0.8);
    close(measured.rms[0], 0.8 / core::f64::consts::SQRT_2);
    // The next pass measures silence.
    assert!(rt.has_effect_tail(engine));
    assert!(rt.begin_processing_pass(engine).unwrap());
    render(&mut rt, engine, &memory, 480);
    rt.end_processing_pass(engine).unwrap();
    assert_eq!(levels(&rt, voice, 0).peak, [0.0]);
    assert!(!rt.has_effect_tail(engine));
    assert!(!rt.has_started_voices());
}

#[test]
fn a_reflection_arrives_after_the_documented_delay() {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &impulse(2400), 0);
    add_reverb(&mut rt, voice, 1, &single_reflection(20));
    rt.start(voice, 0, 0).unwrap();
    let output = render(&mut rt, engine, &memory, 2400);
    let loud: Vec<usize> = (0..output.len())
        .filter(|&n| output[n].abs() > 1e-3)
        .collect();
    assert_eq!(loud, [960], "20 ms at 48 kHz");
    assert!((output[960] - 1.0).abs() < 1e-3, "{}", output[960]);
}

#[test]
fn reverb_delays_scale_with_the_voice_rate_as_documented() {
    // The documented example: 300 ms is 300 ms at 48 kHz and 150 ms in a
    // 24 kHz voice.
    for (rate, expected) in [(48_000, 14_400), (24_000, 7200)] {
        let (mut rt, engine) = engine(1);
        let submix = rt.create_submix_voice(engine, 1, rate, 0, 0).unwrap();
        let mut memory = Samples::default();
        let voice = source(&mut rt, engine, 0, &mut memory, &impulse(16_000), 0);
        add_reverb(&mut rt, submix, 1, &single_reflection(300));
        rt.set_output_voices(voice, Some(&[submix])).unwrap();
        rt.start(voice, 0, 0).unwrap();
        let output = render(&mut rt, engine, &memory, 16_000);
        let first = output
            .iter()
            .position(|sample| sample.abs() > 1e-3)
            .expect("a reflection");
        // The converter from the submix rate delays by one of its frames.
        assert!(
            (expected..=expected + 4).contains(&first),
            "{rate}: {first}"
        );
    }
}

#[test]
fn the_late_field_loses_sixty_decibels_over_the_decay_time() {
    let decay = 1.0f32;
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &impulse(72_000), 0);
    // One comb without diffusion leaves a plain train of echoes.
    add_reverb(
        &mut rt,
        voice,
        1,
        &ReverbParameters {
            reflections_delay: 0,
            reverb_delay: 0,
            late_diffusion: 0,
            early_diffusion: 0,
            reflections_gain: -100.0,
            density: 0.0,
            decay_time: decay,
            ..ReverbParameters::default()
        },
    );
    rt.start(voice, 0, 0).unwrap();
    let output = render(&mut rt, engine, &memory, 72_000);
    let echoes: Vec<usize> = (1..output.len())
        .filter(|&n| output[n].abs() > 1e-5)
        .collect();
    let spacing = echoes[0];
    assert!(echoes.len() >= 30);
    for (index, &at) in echoes.iter().enumerate() {
        assert_eq!(at, spacing * (index + 1), "regular echoes");
        let seconds = at as f64 / f64::from(RATE);
        let expected = -60.0 * seconds / f64::from(decay);
        let measured = 20.0 * output[at].abs().log10();
        assert!(
            (measured - expected).abs() < 0.05,
            "{seconds} s: {measured} dB against {expected} dB"
        );
    }
}

#[test]
fn the_reverb_rings_after_the_dry_signal_ends_and_then_settles() {
    let (mut rt, engine) = engine(2);
    let mut memory = Samples::default();
    let voice = rt
        .create_source_voice(engine, &float32(1, RATE), 0, 2.0, 0, 0, 0)
        .unwrap();
    let buffer = memory.buffer(&sine(500.0, 0.5, 480), XAUDIO2_END_OF_STREAM, 0);
    rt.submit_source_buffer(voice, &buffer, 0).unwrap();
    add_reverb(
        &mut rt,
        voice,
        1,
        &ReverbParameters {
            decay_time: 0.1,
            ..ReverbParameters::default()
        },
    );
    rt.start(voice, 0, 0).unwrap();
    render(&mut rt, engine, &memory, 480);
    assert_eq!(rt.state(voice, 0).unwrap().buffers_queued, 0);
    let tail = render(&mut rt, engine, &memory, 9600);
    assert!(tail.iter().any(|sample| sample.abs() > 0.01));
    assert!(rt.has_started_voices(), "the tail keeps the engine busy");
    // 400 dB below full scale takes under seven decay times.
    render(&mut rt, engine, &memory, 96_000);
    assert!(!rt.has_effect_tail(engine));
    assert!(!rt.has_started_voices());
    let silence = render(&mut rt, engine, &memory, 480);
    assert!(silence.iter().all(|sample| *sample == 0.0));
}

fn tail_after_stop(flags: u32) -> (Vec<f64>, Vec<f64>, bool) {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &sine(500.0, 0.5, 4800), 0);
    add_reverb(&mut rt, voice, 1, &ReverbParameters::default());
    rt.start(voice, 0, 0).unwrap();
    render(&mut rt, engine, &memory, 2400);
    rt.stop(voice, flags, 0).unwrap();
    let busy = rt.has_effect_tail(engine);
    let queued = rt.state(voice, 0).unwrap();
    let stopped = render(&mut rt, engine, &memory, 2400);
    // A stopped voice reads nothing, with or without tails.
    assert_eq!(rt.state(voice, 0).unwrap(), queued);
    rt.stop(voice, 0, 0).unwrap();
    assert!(!rt.has_effect_tail(engine));
    let silent = render(&mut rt, engine, &memory, 480);
    (stopped, silent, busy)
}

#[test]
fn stopping_plays_the_tail_only_when_asked() {
    let (tail, silent, busy) = tail_after_stop(XAUDIO2_PLAY_TAILS);
    assert!(busy);
    assert!(tail.iter().any(|sample| sample.abs() > 0.01));
    assert!(silent.iter().all(|sample| *sample == 0.0));
    let (cut, silent, busy) = tail_after_stop(0);
    assert!(!busy);
    assert!(cut.iter().all(|sample| *sample == 0.0));
    assert!(silent.iter().all(|sample| *sample == 0.0));
}

#[test]
fn a_disabled_effect_passes_the_signal_through() {
    let run = |chain: Option<bool>| {
        let (mut rt, engine) = engine(1);
        let mut memory = Samples::default();
        let voice = source(&mut rt, engine, 0, &mut memory, &sine(440.0, 0.4, 1920), 0);
        if let Some(enabled) = chain {
            let reverb = rt.create_effect(EffectKind::Reverb).unwrap();
            rt.set_effect_chain(
                voice,
                Some(&[EffectDescriptor {
                    effect: reverb,
                    initial_state: enabled,
                    output_channels: 1,
                }]),
            )
            .unwrap();
        }
        rt.start(voice, 0, 0).unwrap();
        let mut output = render(&mut rt, engine, &memory, 960);
        if chain == Some(true) {
            assert!(rt.effect_enabled(voice, 0).unwrap());
            rt.disable_effect(voice, 0, 0).unwrap();
            assert!(!rt.effect_enabled(voice, 0).unwrap());
            assert!(!rt.has_effect_tail(engine));
        }
        output.extend(render(&mut rt, engine, &memory, 960));
        output
    };
    let dry = run(None);
    assert_eq!(run(Some(false)), dry);
    let toggled = run(Some(true));
    assert_ne!(toggled[..960], dry[..960]);
    assert_eq!(toggled[960..], dry[960..]);
}

#[test]
fn enabling_and_parameter_changes_follow_operation_sets() {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &[0.0; 48], 255);
    let reverb = rt.create_effect(EffectKind::Reverb).unwrap();
    rt.set_effect_chain(voice, Some(&[on(reverb, 1)])).unwrap();
    let settings = single_reflection(7);
    rt.disable_effect(voice, 0, 4).unwrap();
    rt.set_reverb_parameters(voice, 0, &settings, 4).unwrap();
    assert!(rt.effect_enabled(voice, 0).unwrap());
    assert_eq!(
        rt.effect_readout(voice, 0).unwrap(),
        EffectReadout::Reverb(ReverbParameters::default())
    );
    assert!(
        matches!(rt.set_effect_chain(voice, None), Err(Error::InvalidCall(_))),
        "pending effect operations pin the chain"
    );
    rt.commit_changes(engine, 4).unwrap();
    assert!(!rt.effect_enabled(voice, 0).unwrap());
    assert_eq!(
        rt.effect_readout(voice, 0).unwrap(),
        EffectReadout::Reverb(settings)
    );
    // During a pass an ordinary change waits; one from a callback does not.
    rt.begin_processing_pass(engine).unwrap();
    rt.enable_effect(voice, 0, 0).unwrap();
    assert!(!rt.effect_enabled(voice, 0).unwrap());
    rt.with_operation_context(true, |rt| {
        assert!(matches!(
            rt.set_effect_chain(voice, None),
            Err(Error::InvalidCall(_))
        ));
        rt.set_reverb_parameters(voice, 0, &ReverbParameters::default(), 0)
            .unwrap();
    });
    assert_eq!(
        rt.effect_readout(voice, 0).unwrap(),
        EffectReadout::Reverb(ReverbParameters::default())
    );
    rt.end_processing_pass(engine).unwrap();
    rt.begin_processing_pass(engine).unwrap();
    assert!(rt.effect_enabled(voice, 0).unwrap());
}

#[test]
fn a_failed_render_leaves_the_effect_memory_untouched() {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let first = source(&mut rt, engine, 0, &mut memory, &sine(900.0, 0.5, 960), 0);
    add_reverb(&mut rt, first, 1, &ReverbParameters::default());
    let second = source(&mut rt, engine, 0, &mut memory, &[0.0; 960], 0);
    rt.start(first, 0, 0).unwrap();
    rt.start(second, 0, 0).unwrap();
    // The first voice renders, then the second cannot be read.
    let broken = BASE + 960 * 4;
    assert!(
        rt.render_engine_unclipped(engine, 480, |address, output| {
            if address >= broken {
                return Err(Error::Pointer("gone"));
            }
            memory.read(address, output)
        })
        .is_err()
    );
    let after_failure = render(&mut rt, engine, &memory, 960);

    let (mut clean, clean_engine) = support::engine(1);
    let mut clean_memory = Samples::default();
    let voice = source(
        &mut clean,
        clean_engine,
        0,
        &mut clean_memory,
        &sine(900.0, 0.5, 960),
        0,
    );
    add_reverb(&mut clean, voice, 1, &ReverbParameters::default());
    clean.start(voice, 0, 0).unwrap();
    assert_eq!(
        after_failure,
        render(&mut clean, clean_engine, &clean_memory, 960)
    );
}

#[test]
fn a_full_graph_renders_identically_every_time() {
    let run = || {
        let (mut rt, engine) = engine(6);
        let master = rt.mastering_voice(engine).unwrap();
        let reverb = rt.create_effect(EffectKind::Reverb).unwrap();
        let meter = rt.create_effect(EffectKind::VolumeMeter).unwrap();
        let submix = rt
            .create_submix_voice_with(
                engine,
                1,
                RATE,
                0,
                0,
                None,
                Some(&[on(reverb, 6), on(meter, 6)]),
            )
            .unwrap();
        assert_eq!(rt.voice_output_channels(submix).unwrap(), 6);
        assert_eq!(rt.channel_volumes(submix).unwrap().len(), 6);
        assert_eq!(rt.output_sends(submix).unwrap()[0].1.len(), 36);
        let mut memory = Samples::default();
        let voice = source(&mut rt, engine, 0, &mut memory, &sine(310.0, 0.8, 960), 0);
        rt.set_output_sends(
            voice,
            Some(&[SendDescriptor {
                destination: submix,
                use_filter: false,
            }]),
        )
        .unwrap();
        let master_meter = rt.create_effect(EffectKind::VolumeMeter).unwrap();
        rt.set_effect_chain(master, Some(&[on(master_meter, 6)]))
            .unwrap();
        rt.start(voice, 0, 0).unwrap();
        let mut output = render(&mut rt, engine, &memory, 2400);
        let surround = levels(&rt, submix, 1);
        let device = levels(&rt, master, 0);
        output.extend(render(&mut rt, engine, &memory, 2400));
        (output, surround, device)
    };
    let (output, surround, device) = run();
    assert!(output.iter().any(|sample| sample.abs() > 0.01));
    // The reverb leaves the center and low frequency channels silent.
    for channel in [0, 1, 4, 5] {
        assert!(surround.peak[channel] > 0.001, "{channel}: {surround:?}");
    }
    assert_eq!((surround.peak[2], surround.peak[3]), (0.0, 0.0));
    assert_eq!(device, surround);
    assert_eq!(run(), (output, surround, device));
}

#[test]
fn chains_are_validated_and_failures_keep_the_previous_chain() {
    let (mut rt, engine) = engine(2);
    let master = rt.mastering_voice(engine).unwrap();
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &[0.0; 48], 0);
    let other = source(&mut rt, engine, 0, &mut memory, &[0.0; 48], 0);
    let meter = rt.create_effect(EffectKind::VolumeMeter).unwrap();
    let reverb = rt.create_effect(EffectKind::Reverb).unwrap();
    rt.set_effect_chain(voice, Some(&[on(meter, 1)])).unwrap();
    let invalid_arguments: [Vec<EffectDescriptor>; 6] = [
        vec![],
        vec![on(reverb, 2)],
        // The voice produces one channel from creation on.
        vec![on(reverb, 6)],
        vec![on(meter, 2)],
        vec![on(meter, 1), on(reverb, 0)],
        (0..=MAX_EFFECTS_PER_VOICE).map(|_| on(meter, 1)).collect(),
    ];
    for chain in invalid_arguments {
        assert!(
            matches!(
                rt.set_effect_chain(voice, Some(&chain)),
                Err(Error::InvalidArg(_))
            ),
            "{chain:?}"
        );
    }
    for (target, chain) in [
        (voice, vec![on(meter, 1), on(meter, 1)]),
        (other, vec![on(meter, 1)]),
    ] {
        assert!(matches!(
            rt.set_effect_chain(target, Some(&chain)),
            Err(Error::InvalidCall(_))
        ));
    }
    assert_eq!(rt.effect_chain_length(voice).unwrap(), 1);
    assert_eq!(
        rt.chain_effect_kind(voice, 0).unwrap(),
        EffectKind::VolumeMeter
    );
    assert!(matches!(
        rt.effect_enabled(voice, 1),
        Err(Error::InvalidCall(_))
    ));
    assert!(matches!(
        rt.enable_effect(voice, 1, 0),
        Err(Error::InvalidCall(_))
    ));
    assert!(matches!(
        rt.set_reverb_parameters(voice, 0, &ReverbParameters::default(), 0),
        Err(Error::InvalidCall(_))
    ));
    // A channel-changing effect must start enabled and stay enabled.
    let disabled = EffectDescriptor {
        effect: reverb,
        initial_state: false,
        output_channels: 6,
    };
    let create = |rt: &mut Runtime, chain: &[EffectDescriptor]| {
        rt.create_source_voice_with(engine, &float32(1, RATE), 0, 2.0, None, Some(chain))
    };
    let before = rt.diagnostics();
    assert!(matches!(
        create(&mut rt, &[disabled]),
        Err(Error::InvalidArg(_))
    ));
    assert_eq!(rt.diagnostics(), before, "nothing is left behind");
    let surround = create(&mut rt, &[on(reverb, 6)]).unwrap();
    assert!(matches!(
        rt.disable_effect(surround, 0, 0),
        Err(Error::InvalidCall(_))
    ));
    assert!(matches!(
        rt.set_effect_chain(surround, None),
        Err(Error::InvalidArg(_))
    ));
    assert!(matches!(
        rt.set_output_matrix(surround, None, 1, 2, &[1.0, 1.0], 0),
        Err(Error::InvalidArg(_))
    ));
    rt.set_output_matrix(surround, None, 6, 2, &[0.5; 12], 0)
        .unwrap();
    // A mastering chain keeps the channel count of the device.
    let widening = rt.create_effect(EffectKind::Reverb).unwrap();
    assert!(matches!(
        rt.set_effect_chain(master, Some(&[on(widening, 6)])),
        Err(Error::InvalidArg(_))
    ));
    rt.set_effect_chain(master, Some(&[on(widening, 2)]))
        .unwrap();
    // An instance becomes free for another voice once its chain lets it go.
    rt.set_effect_chain(voice, None).unwrap();
    rt.set_effect_chain(other, Some(&[on(meter, 1)])).unwrap();
}

fn reverb_chain_at(rt: &mut Runtime, engine: EngineId, rate: u32) -> Result<VoiceId, Error> {
    let reverb = rt.create_effect(EffectKind::Reverb)?;
    let voice = rt.create_submix_voice_with(engine, 1, rate, 0, 0, None, Some(&[on(reverb, 1)]));
    rt.release_effect(reverb)?;
    voice
}

#[test]
fn the_reverb_accepts_only_its_documented_rates() {
    let (mut rt, engine) = engine(2);
    for rate in [20_000, 32_000, 48_000] {
        reverb_chain_at(&mut rt, engine, rate).unwrap();
    }
    for rate in [19_900, 48_100, 96_000] {
        assert!(
            matches!(
                reverb_chain_at(&mut rt, engine, rate),
                Err(Error::InvalidArg(_))
            ),
            "{rate}"
        );
    }
    // A source processes its effects at the rate it sends at.
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &[0.0; 48], 0);
    add_reverb(&mut rt, voice, 1, &ReverbParameters::default());
    let slow = rt.create_submix_voice(engine, 1, 8000, 0, 0).unwrap();
    assert!(matches!(
        rt.set_output_voices(voice, Some(&[slow])),
        Err(Error::InvalidCall(_))
    ));
    assert_eq!(rt.output_sends(voice).unwrap().len(), 1);
}

#[test]
fn reverb_settings_are_validated_and_encode_the_packed_structure() {
    let defaults = ReverbParameters::default();
    defaults.validate().unwrap();
    let bytes = defaults.encode();
    assert_eq!(bytes.len(), 57);
    assert_eq!(bytes[0..4], 100.0f32.to_le_bytes());
    assert_eq!(bytes[4..8], 5u32.to_le_bytes());
    assert_eq!(bytes[15..21], [8, 8, 8, 4, 8, 4]);
    assert_eq!(bytes[41..45], 1.0f32.to_le_bytes());
    assert_eq!(bytes[53..57], [0; 4]);
    assert_eq!(ReverbParameters::parse(&bytes), defaults);
    let changes: [fn(&mut ReverbParameters); 12] = [
        |p| p.wet_dry_mix = 100.1,
        |p| p.wet_dry_mix = f32::NAN,
        |p| p.reflections_delay = 301,
        |p| p.reverb_delay = 86,
        |p| p.rear_delay = 6,
        |p| p.early_diffusion = 16,
        |p| p.high_eq_gain = 9,
        |p| p.high_eq_cutoff = 15,
        |p| p.room_filter_freq = 19.0,
        |p| p.decay_time = 0.09,
        |p| p.decay_time = f32::INFINITY,
        |p| p.room_size = 0.5,
    ];
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &[0.0; 48], 0);
    add_reverb(&mut rt, voice, 1, &defaults);
    for (index, change) in changes.iter().enumerate() {
        let mut bad = defaults;
        change(&mut bad);
        assert!(
            matches!(
                rt.set_reverb_parameters(voice, 0, &bad, 0),
                Err(Error::InvalidArg(_))
            ),
            "change {index}"
        );
    }
    assert_eq!(
        rt.effect_readout(voice, 0).unwrap(),
        EffectReadout::Reverb(defaults)
    );
}

#[test]
fn effect_instances_live_while_a_reference_or_a_chain_holds_them() {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(&mut rt, engine, 0, &mut memory, &[0.0; 48], 0);
    let reverb = rt.create_effect(EffectKind::Reverb).unwrap();
    assert_eq!(rt.add_effect_reference(reverb).unwrap(), 2);
    assert_eq!(rt.release_effect(reverb).unwrap(), 1);
    rt.set_effect_chain(voice, Some(&[on(reverb, 1)])).unwrap();
    assert_eq!(rt.effect_voice(reverb).unwrap(), Some(voice));
    let settings = single_reflection(33);
    rt.set_reverb_parameters(voice, 0, &settings, 0).unwrap();
    // The settings stay with the instance across chains.
    rt.set_effect_chain(voice, None).unwrap();
    assert_eq!(rt.effect_voice(reverb).unwrap(), None);
    rt.set_effect_chain(voice, Some(&[on(reverb, 1)])).unwrap();
    assert_eq!(
        rt.effect_readout(voice, 0).unwrap(),
        EffectReadout::Reverb(settings)
    );
    assert_eq!(rt.release_effect(reverb).unwrap(), 0);
    assert_eq!(rt.diagnostics().effects, 1, "the chain still holds it");
    rt.destroy_voice(voice).unwrap();
    assert_eq!(rt.diagnostics().effects, 0);
    assert!(matches!(
        rt.effect_references(reverb),
        Err(Error::InvalidCall(_))
    ));
    // Releasing an engine detaches the chains it holds.
    let held = rt.create_effect(EffectKind::VolumeMeter).unwrap();
    let voice = source(&mut rt, engine, 0, &mut memory, &[0.0; 48], 0);
    rt.set_effect_chain(voice, Some(&[on(held, 1)])).unwrap();
    rt.release_engine(engine).unwrap();
    assert_eq!(rt.effect_voice(held).unwrap(), None);
    rt.release_effect(held).unwrap();
    for _ in 0..MAX_EFFECT_INSTANCES {
        rt.create_effect(EffectKind::VolumeMeter).unwrap();
    }
    assert!(matches!(
        rt.create_effect(EffectKind::VolumeMeter),
        Err(Error::OutOfMemory(_))
    ));
}

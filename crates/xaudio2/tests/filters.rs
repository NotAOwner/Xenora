// SPDX-License-Identifier: GPL-3.0-or-later

//! Voice and send filters. The expected responses are transfer functions
//! derived algebraically from the published difference equations and evaluated
//! with complex arithmetic; they share no code with the filter.

mod support;

use support::{RATE, Samples, engine, float32, render, sine, source};
use xenora_xaudio2::consts::{XAUDIO2_SEND_USEFILTER, XAUDIO2_VOICE_USEFILTER};
use xenora_xaudio2::{Error, FilterParameters, FilterType, SendDescriptor};

#[derive(Clone, Copy)]
struct Complex(f64, f64);

impl Complex {
    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0, self.1 + other.1)
    }
    fn mul(self, other: Self) -> Self {
        Self(
            self.0 * other.0 - self.1 * other.1,
            self.0 * other.1 + self.1 * other.0,
        )
    }
    fn div(self, other: Self) -> Self {
        let norm = other.0 * other.0 + other.1 * other.1;
        let top = self.mul(Self(other.0, -other.1));
        Self(top.0 / norm, top.1 / norm)
    }
    fn abs(self) -> f64 {
        self.0.hypot(self.1)
    }
}

/// A polynomial in z^-1 evaluated on the unit circle.
fn polynomial(coefficients: &[f64], omega: f64) -> Complex {
    coefficients
        .iter()
        .enumerate()
        .fold(Complex(0.0, 0.0), |sum, (power, &value)| {
            let angle = -omega * power as f64;
            sum.add(Complex(value * angle.cos(), value * angle.sin()))
        })
}

fn expected(kind: FilterType, f: f64, q: f64, frequency: f64) -> Complex {
    let omega = core::f64::consts::TAU * frequency / f64::from(RATE);
    let svf = [1.0, -(2.0 - f * q - f * f), 1.0 - f * q];
    let one_pole = [1.0, -(1.0 - f)];
    let (top, bottom): (Vec<f64>, &[f64]) = match kind {
        FilterType::LowPass => (vec![0.0, f * f], &svf),
        FilterType::BandPass => (vec![f, -f], &svf),
        FilterType::HighPass => (vec![1.0, -2.0, 1.0], &svf),
        FilterType::Notch => (vec![1.0, -(2.0 - f * f), 1.0], &svf),
        FilterType::LowPassOnePole => (vec![f], &one_pole),
        FilterType::HighPassOnePole => (vec![1.0 - f, -(1.0 - f)], &one_pole),
    };
    polynomial(&top, omega).div(polynomial(bottom, omega))
}

/// The documented coefficient of a cutoff frequency.
fn coefficient(cutoff: f64) -> f32 {
    (2.0 * (core::f64::consts::PI * cutoff / f64::from(RATE)).sin()) as f32
}

/// The amplitude of one frequency over a whole number of its periods.
fn amplitude(signal: &[f64], frequency: f64) -> f64 {
    let omega = core::f64::consts::TAU * frequency / f64::from(RATE);
    let (mut s, mut c) = (0.0, 0.0);
    for (n, sample) in signal.iter().enumerate() {
        s += sample * (omega * n as f64).sin();
        c += sample * (omega * n as f64).cos();
    }
    2.0 * s.hypot(c) / signal.len() as f64
}

fn settled_amplitude(parameters: FilterParameters, frequency: f64) -> f64 {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(
        &mut rt,
        engine,
        XAUDIO2_VOICE_USEFILTER,
        &mut memory,
        &sine(frequency, 0.5, 14_400),
        0,
    );
    rt.set_filter_parameters(voice, parameters, 0).unwrap();
    rt.start(voice, 0, 0).unwrap();
    let output = render(&mut rt, engine, &memory, 14_400);
    amplitude(&output[9600..], frequency) / 0.5
}

#[test]
fn state_variable_responses_match_their_transfer_functions() {
    let f = coefficient(1000.0);
    for kind in [
        FilterType::LowPass,
        FilterType::BandPass,
        FilterType::HighPass,
        FilterType::Notch,
    ] {
        for q in [1.0f32, 0.25] {
            for frequency in [100.0, 1000.0, 4000.0] {
                let measured = settled_amplitude(
                    FilterParameters {
                        filter_type: kind,
                        frequency: f,
                        one_over_q: q,
                    },
                    frequency,
                );
                let ideal = expected(kind, f64::from(f), f64::from(q), frequency).abs();
                assert!(
                    (measured - ideal).abs() < 1e-4 * ideal.max(1.0),
                    "{kind:?} q={q} at {frequency} Hz: {measured} against {ideal}"
                );
            }
        }
    }
}

#[test]
fn filters_pass_and_reject_the_expected_bands() {
    let at = |kind, one_over_q, frequency| {
        settled_amplitude(
            FilterParameters {
                filter_type: kind,
                frequency: coefficient(1000.0),
                one_over_q,
            },
            frequency,
        )
    };
    // Occlusion style low-pass: the low tone passes, the high tone does not.
    assert!((at(FilterType::LowPass, 1.0, 100.0) - 1.0).abs() < 0.02);
    assert!(at(FilterType::LowPass, 1.0, 8000.0) < 0.02);
    assert!(at(FilterType::HighPass, 1.0, 100.0) < 0.02);
    assert!((at(FilterType::HighPass, 1.0, 8000.0) - 1.0).abs() < 0.1);
    assert!(at(FilterType::Notch, 1.0, 1000.0) < 1e-3, "center");
    assert!(at(FilterType::Notch, 1.0, 100.0) > 0.95);
    // The public article on XAudio2 filters states that the band-pass gain at
    // the center frequency equals Q.
    for one_over_q in [1.0f32, 0.5, 0.25] {
        let gain = at(FilterType::BandPass, one_over_q, 1000.0);
        assert!(
            (gain - f64::from(1.0 / one_over_q)).abs() < 1e-3,
            "1/Q={one_over_q}: {gain}"
        );
    }
}

#[test]
fn one_pole_responses_match_their_transfer_functions() {
    for kind in [FilterType::LowPassOnePole, FilterType::HighPassOnePole] {
        for frequency in [100.0, 2000.0, 12_000.0] {
            let measured = settled_amplitude(
                FilterParameters {
                    filter_type: kind,
                    frequency: 0.2,
                    // The one-pole responses ignore the damping.
                    one_over_q: 0.3,
                },
                frequency,
            );
            let ideal = expected(kind, f64::from(0.2f32), 0.0, frequency).abs();
            assert!(
                (measured - ideal).abs() < 1e-4,
                "{kind:?} at {frequency} Hz: {measured} against {ideal}"
            );
        }
    }
}

#[test]
fn the_default_filter_leaves_every_sample_unchanged() {
    let tone: Vec<f32> = sine(3170.0, 0.7, 960);
    let output = |flags| {
        let (mut rt, engine) = engine(1);
        let mut memory = Samples::default();
        let voice = source(&mut rt, engine, flags, &mut memory, &tone, 0);
        rt.set_volume(voice, 0.3, 0).unwrap();
        rt.start(voice, 0, 0).unwrap();
        render(&mut rt, engine, &memory, 960)
    };
    assert_eq!(output(XAUDIO2_VOICE_USEFILTER), output(0));
}

#[test]
fn filter_settings_are_validated_and_failures_change_nothing() {
    let (mut rt, engine) = engine(2);
    let mut memory = Samples::default();
    let voice = source(
        &mut rt,
        engine,
        XAUDIO2_VOICE_USEFILTER,
        &mut memory,
        &[0.0; 16],
        0,
    );
    assert_eq!(
        rt.filter_parameters(voice).unwrap(),
        FilterParameters::default()
    );
    let good = FilterParameters {
        filter_type: FilterType::Notch,
        frequency: 0.0,
        one_over_q: 1.5,
    };
    rt.set_filter_parameters(voice, good, 0).unwrap();
    for (frequency, one_over_q) in [
        (f32::NAN, 1.0),
        (f32::INFINITY, 1.0),
        (-0.001, 1.0),
        (1.001, 1.0),
        (0.5, 0.0),
        (0.5, -1.0),
        (0.5, 1.501),
        (0.5, f32::NAN),
    ] {
        let bad = FilterParameters {
            filter_type: FilterType::LowPass,
            frequency,
            one_over_q,
        };
        assert!(
            matches!(
                rt.set_filter_parameters(voice, bad, 0),
                Err(Error::InvalidArg(_))
            ),
            "{frequency} {one_over_q}"
        );
    }
    assert_eq!(rt.filter_parameters(voice).unwrap(), good);
    assert!(matches!(FilterType::from_raw(6), Err(Error::InvalidArg(_))));
    for raw in 0..6 {
        assert_eq!(FilterType::from_raw(raw).unwrap().raw(), raw);
    }
}

#[test]
fn filters_need_their_creation_flags() {
    assert_eq!(
        (XAUDIO2_VOICE_USEFILTER, XAUDIO2_SEND_USEFILTER),
        (0x8, 0x80)
    );
    let (mut rt, engine) = engine(2);
    let master = rt.mastering_voice(engine).unwrap();
    let plain = rt
        .create_source_voice(engine, &float32(1, RATE), 0, 2.0, 0, 0, 0)
        .unwrap();
    let settings = FilterParameters::default();
    for voice in [plain, master] {
        assert!(matches!(
            rt.set_filter_parameters(voice, settings, 0),
            Err(Error::InvalidCall(_))
        ));
        assert!(matches!(
            rt.filter_parameters(voice),
            Err(Error::InvalidCall(_))
        ));
    }
    assert!(matches!(
        rt.set_output_filter_parameters(plain, None, settings, 0),
        Err(Error::InvalidCall(_))
    ));
    assert!(matches!(
        rt.output_filter_parameters(plain, Some(master)),
        Err(Error::InvalidCall(_))
    ));
    let submix = rt
        .create_submix_voice(engine, 1, RATE, XAUDIO2_VOICE_USEFILTER, 0)
        .unwrap();
    rt.set_filter_parameters(submix, settings, 0).unwrap();
    rt.set_output_sends(
        plain,
        Some(&[
            SendDescriptor {
                destination: master,
                use_filter: true,
            },
            SendDescriptor {
                destination: submix,
                use_filter: false,
            },
        ]),
    )
    .unwrap();
    // Two sends make a null destination ambiguous.
    assert!(matches!(
        rt.set_output_filter_parameters(plain, None, settings, 0),
        Err(Error::InvalidCall(_))
    ));
    rt.set_output_filter_parameters(plain, Some(master), settings, 0)
        .unwrap();
    assert!(matches!(
        rt.set_output_filter_parameters(plain, Some(submix), settings, 0),
        Err(Error::InvalidCall(_))
    ));
}

#[test]
fn an_output_filter_shapes_only_its_own_send() {
    let (mut rt, engine) = engine(1);
    let master = rt.mastering_voice(engine).unwrap();
    let submix = rt.create_submix_voice(engine, 1, RATE, 0, 0).unwrap();
    let mut memory = Samples::default();
    let frequency = 3000.0;
    let voice = source(
        &mut rt,
        engine,
        0,
        &mut memory,
        &sine(frequency, 0.25, 14_400),
        0,
    );
    rt.set_output_sends(
        voice,
        Some(&[
            SendDescriptor {
                destination: master,
                use_filter: true,
            },
            SendDescriptor {
                destination: submix,
                use_filter: false,
            },
        ]),
    )
    .unwrap();
    let settings = FilterParameters {
        filter_type: FilterType::HighPass,
        frequency: coefficient(2000.0),
        one_over_q: 0.8,
    };
    rt.set_output_filter_parameters(voice, Some(master), settings, 0)
        .unwrap();
    assert_eq!(
        rt.output_filter_parameters(voice, Some(master)).unwrap(),
        settings
    );
    rt.start(voice, 0, 0).unwrap();
    let output = render(&mut rt, engine, &memory, 14_400);
    // The device receives the filtered direct send plus the dry send.
    let ideal = expected(
        FilterType::HighPass,
        f64::from(settings.frequency),
        f64::from(settings.one_over_q),
        frequency,
    )
    .add(Complex(1.0, 0.0))
    .abs();
    let measured = amplitude(&output[9600..], frequency) / 0.25;
    assert!(
        (measured - ideal).abs() < 1e-4,
        "{measured} against {ideal}"
    );
}

#[test]
fn rendering_is_identical_for_any_chunk_size() {
    let render_in = |chunks: &[usize]| {
        let (mut rt, engine) = engine(1);
        let submix = rt
            .create_submix_voice(engine, 1, RATE, XAUDIO2_VOICE_USEFILTER, 0)
            .unwrap();
        let mut memory = Samples::default();
        let voice = source(
            &mut rt,
            engine,
            XAUDIO2_VOICE_USEFILTER,
            &mut memory,
            &sine(730.0, 0.9, 600),
            0,
        );
        rt.set_output_sends(
            voice,
            Some(&[SendDescriptor {
                destination: submix,
                use_filter: true,
            }]),
        )
        .unwrap();
        let settings = |filter_type| FilterParameters {
            filter_type,
            frequency: 0.3,
            one_over_q: 0.2,
        };
        rt.set_filter_parameters(voice, settings(FilterType::BandPass), 0)
            .unwrap();
        rt.set_output_filter_parameters(voice, None, settings(FilterType::Notch), 0)
            .unwrap();
        rt.set_filter_parameters(submix, settings(FilterType::LowPass), 0)
            .unwrap();
        rt.start(voice, 0, 0).unwrap();
        let mut output = Vec::new();
        for &chunk in chunks.iter().cycle() {
            let step = chunk.min(960 - output.len());
            output.extend(render(&mut rt, engine, &memory, step));
            if output.len() == 960 {
                return output;
            }
        }
        unreachable!()
    };
    let whole = render_in(&[480]);
    assert!(whole.iter().any(|sample| sample.abs() > 0.1));
    for chunks in [&[1][..], &[7, 113, 3], &[479, 481]] {
        assert_eq!(render_in(chunks), whole, "{chunks:?}");
    }
}

#[test]
fn operation_sets_defer_filter_changes_until_commit() {
    let (mut rt, engine) = engine(1);
    let mut memory = Samples::default();
    let voice = source(
        &mut rt,
        engine,
        XAUDIO2_VOICE_USEFILTER,
        &mut memory,
        &[0.0; 16],
        0,
    );
    let settings = FilterParameters {
        filter_type: FilterType::HighPass,
        frequency: 0.5,
        one_over_q: 0.5,
    };
    rt.set_filter_parameters(voice, settings, 9).unwrap();
    rt.set_output_sends(voice, None).unwrap();
    assert_eq!(
        rt.filter_parameters(voice).unwrap(),
        FilterParameters::default()
    );
    rt.commit_changes(engine, 9).unwrap();
    assert_eq!(rt.filter_parameters(voice).unwrap(), settings);
    // A pending output filter keeps its send list in place.
    let master = rt.mastering_voice(engine).unwrap();
    rt.set_output_sends(
        voice,
        Some(&[SendDescriptor {
            destination: master,
            use_filter: true,
        }]),
    )
    .unwrap();
    rt.set_output_filter_parameters(voice, None, settings, 3)
        .unwrap();
    assert!(matches!(
        rt.set_output_sends(voice, None),
        Err(Error::InvalidCall(_))
    ));
    rt.commit_changes(engine, 3).unwrap();
    assert_eq!(rt.output_filter_parameters(voice, None).unwrap(), settings);
    // A new send list starts with default filters.
    rt.set_output_sends(
        voice,
        Some(&[SendDescriptor {
            destination: master,
            use_filter: true,
        }]),
    )
    .unwrap();
    assert_eq!(
        rt.output_filter_parameters(voice, None).unwrap(),
        FilterParameters::default()
    );
}

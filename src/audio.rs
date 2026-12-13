//! Procedural cockpit audio: piston engine (firing pulses at the cylinder
//! rate, exhaust resonance, propeller blade-pass buzz), airflow noise,
//! runway rumble and the stall warning horn. Synthesised on the audio
//! thread from parameters the game updates every frame, so it follows RPM
//! and airspeed continuously with no sample assets. `M` mutes.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use bevy::audio::{AddAudioSource, ChannelCount, SampleRate, Source};
use bevy::prelude::*;

use crate::camera::CameraMode;
use crate::input::PilotControls;
use crate::sim::Sim;

const SAMPLE_RATE: u32 = 44_100;
/// Angle of attack (deg) at which the C172 stall horn sounds (~5-10 kt
/// above the stall).
const STALL_WARN_ALPHA: f64 = 14.0;

/// Lock-free f32 shared between the game and audio threads.
#[derive(Default)]
struct Param(AtomicU32);

impl Param {
    fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

#[derive(Default)]
struct Params {
    rpm: Param,
    /// 0..1 engine load (throttle with some manifold-pressure feel).
    load: Param,
    airspeed_kts: Param,
    ground_speed_kts: Param,
    /// 1 on the ground, 0 airborne.
    on_ground: Param,
    stall_horn: Param,
    /// 1 inside the cabin, 0 outside.
    inside: Param,
    master: Param,
}

#[derive(Asset, TypePath, Clone)]
struct Synth {
    params: Arc<Params>,
}

/// One-pole low-pass filter.
#[derive(Default, Clone, Copy)]
struct Lp(f32);

impl Lp {
    fn run(&mut self, x: f32, cutoff_hz: f32) -> f32 {
        let a = 1.0 - (-TAU * cutoff_hz / SAMPLE_RATE as f32).exp();
        self.0 += (x - self.0) * a;
        self.0
    }
}

/// Two-pole resonant band-pass (state-variable filter).
#[derive(Default, Clone, Copy)]
struct Bp {
    low: f32,
    band: f32,
}

impl Bp {
    fn run(&mut self, x: f32, freq: f32, q: f32) -> f32 {
        let f = 2.0 * (std::f32::consts::PI * freq / SAMPLE_RATE as f32).sin();
        let high = x - self.low - self.band / q;
        self.band += f * high;
        self.low += f * self.band;
        self.band
    }
}

struct Decoder {
    p: Arc<Params>,
    // Smoothed parameters (avoid zipper noise from per-frame updates).
    rpm: f32,
    load: f32,
    ias: f32,
    gs: f32,
    ground: f32,
    horn_gain: f32,
    inside: f32,
    master: f32,
    // Oscillator and filter state.
    fire_phase: f32,
    pulse_t: f32,
    pulse_amp: f32,
    prop_phase: f32,
    horn_phase: f32,
    noise: u32,
    exhaust: Bp,
    exhaust2: Bp,
    body: Lp,
    wind_lp: Lp,
    wind_bp: Bp,
    rumble: Lp,
    cabin: Lp,
    cabin2: Lp,
    dc: Lp,
    counter: u32,
}

impl Decoder {
    fn white(&mut self) -> f32 {
        // xorshift32
        let mut x = self.noise;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.noise = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    fn smooth_params(&mut self) {
        let k = 0.02; // per 64-sample block, ~70 ms time constant
        let p = &self.p;
        self.rpm += (p.rpm.get() - self.rpm) * k;
        self.load += (p.load.get() - self.load) * k;
        self.ias += (p.airspeed_kts.get() - self.ias) * k;
        self.gs += (p.ground_speed_kts.get() - self.gs) * k;
        self.ground += (p.on_ground.get() - self.ground) * 0.1;
        self.horn_gain += (p.stall_horn.get() - self.horn_gain) * 0.15;
        self.inside += (p.inside.get() - self.inside) * 0.1;
        self.master += (p.master.get() - self.master) * 0.1;
    }

    fn sample(&mut self) -> f32 {
        if self.counter.is_multiple_of(64) {
            self.smooth_params();
        }
        self.counter = self.counter.wrapping_add(1);
        let dt = 1.0 / SAMPLE_RATE as f32;
        let rpm = self.rpm.max(0.0);
        let running = (rpm / 400.0).clamp(0.0, 1.0);

        // Four-cylinder four-stroke: two firings per revolution.
        let fire_hz = rpm / 60.0 * 2.0;
        self.fire_phase += fire_hz * dt;
        if self.fire_phase >= 1.0 {
            self.fire_phase -= 1.0;
            self.pulse_t = 0.0;
            // Cycle-to-cycle variation makes it sound mechanical.
            self.pulse_amp = 0.8 + 0.4 * (self.white() * 0.5 + 0.5);
        }
        self.pulse_t += dt;
        let decay = 90.0 + rpm * 0.02;
        let pulse = self.pulse_amp * (-self.pulse_t * decay).exp() * (0.7 + 0.3 * self.white());
        let load = self.load;
        let exhaust = self.exhaust.run(pulse, 110.0 + rpm * 0.03, 2.5) * 1.4 + self.exhaust2.run(pulse, 420.0, 4.0) * 0.5 * (0.3 + load);
        let engine = self.body.run(exhaust + pulse * 0.25, 900.0 + 1800.0 * load) * (0.35 + 0.65 * load) * running;

        // Two-blade propeller: buzz at the blade-pass frequency.
        let blade_hz = rpm / 60.0 * 2.0;
        self.prop_phase = (self.prop_phase + blade_hz * dt) % 1.0;
        let saw = self.prop_phase * 2.0 - 1.0;
        let prop = (saw * 0.6 + (self.prop_phase * TAU * 2.0).sin() * 0.4) * (rpm / 2700.0).powi(2) * (0.4 + 0.6 * load) * 0.35;

        // Airflow over the airframe.
        let ias = self.ias.max(0.0);
        let w = self.white();
        let wind_level = (ias / 120.0).powi(2).min(1.6);
        let wind = (self.wind_lp.run(w, 250.0 + ias * 9.0) * 0.8 + self.wind_bp.run(w, 900.0 + ias * 6.0, 0.8) * 0.15) * wind_level * 0.9;

        // Tyres on the runway.
        let r = self.white();
        let rumble = self.rumble.run(r, 70.0 + self.gs) * (self.gs / 40.0).min(1.0) * self.ground * 2.2;

        // Stall horn: reed-like tone around 1.6 kHz with a slight warble.
        self.horn_phase = (self.horn_phase + (1600.0 + 25.0 * (self.counter as f32 * dt * 9.0).sin()) * dt) % 1.0;
        let horn = if self.horn_phase < 0.5 { 1.0 } else { -1.0 } * 0.12 * self.horn_gain;

        let mut mix = engine * 0.9 + prop + wind + rumble;
        // Inside the cabin: the airframe filters the highs; the horn is in
        // the cabin with you.
        let muffled = self.cabin2.run(self.cabin.run(mix, 2200.0), 2200.0);
        mix = mix * (1.0 - self.inside) + muffled * self.inside * 1.3;
        mix += horn * (0.4 + 0.6 * self.inside);
        // Remove DC and soft-clip.
        let dc = self.dc.run(mix, 15.0);
        ((mix - dc) * 0.9).tanh() * self.master
    }
}

impl Iterator for Decoder {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        Some(self.sample())
    }
}

impl Source for Decoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(1).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(SAMPLE_RATE).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

impl Decodable for Synth {
    type Decoder = Decoder;
    fn decoder(&self) -> Decoder {
        Decoder {
            p: self.params.clone(),
            rpm: 0.0,
            load: 0.0,
            ias: 0.0,
            gs: 0.0,
            ground: 1.0,
            horn_gain: 0.0,
            inside: 0.0,
            master: 0.0,
            fire_phase: 0.0,
            pulse_t: 1.0,
            pulse_amp: 0.0,
            prop_phase: 0.0,
            horn_phase: 0.0,
            noise: 0x1234_5678,
            exhaust: Bp::default(),
            exhaust2: Bp::default(),
            body: Lp::default(),
            wind_lp: Lp::default(),
            wind_bp: Bp::default(),
            rumble: Lp::default(),
            cabin: Lp::default(),
            cabin2: Lp::default(),
            dc: Lp::default(),
            counter: 0,
        }
    }
}

#[derive(Resource)]
pub struct AudioState {
    params: Arc<Params>,
    pub muted: bool,
}

pub struct SimAudioPlugin;

impl Plugin for SimAudioPlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_source::<Synth>()
            .add_systems(Startup, start_audio)
            .add_systems(Update, update_audio);
    }
}

fn start_audio(mut commands: Commands, mut synths: ResMut<Assets<Synth>>) {
    let params = Arc::new(Params::default());
    let muted = std::env::var_os("ZV_MUTE").is_some();
    commands.spawn(AudioPlayer(synths.add(Synth { params: params.clone() })));
    commands.insert_resource(AudioState { params, muted });
}

fn update_audio(
    mut state: ResMut<AudioState>,
    sim: Res<Sim>,
    controls: Res<PilotControls>,
    mode: Res<CameraMode>,
    keys: Res<ButtonInput<KeyCode>>,
    screen: Res<State<crate::menu::Screen>>,
) {
    // In the menu M is typed into the airport search instead.
    if keys.just_pressed(KeyCode::KeyM) && *screen.get() == crate::menu::Screen::Flying {
        state.muted = !state.muted;
    }
    let s = &sim.curr;
    let p = &state.params;
    p.rpm.set(s.engine_rpm as f32);
    p.load.set(controls.0.throttle.clamp(0.0, 1.0) as f32);
    p.airspeed_kts.set(s.ias_kts as f32);
    p.ground_speed_kts.set(s.ground_speed_kts as f32);
    p.on_ground.set(if s.on_ground { 1.0 } else { 0.0 });
    let horn = !s.on_ground && s.ias_kts > 15.0 && s.alpha_deg > STALL_WARN_ALPHA;
    p.stall_horn.set(if horn { 1.0 } else { 0.0 });
    p.inside.set(if *mode == CameraMode::Cockpit { 1.0 } else { 0.0 });
    let paused = sim.paused || sim.error.is_some();
    p.master.set(if state.muted || paused { 0.0 } else { 0.55 });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoder(rpm: f32, ias: f32) -> Decoder {
        let params = Arc::new(Params::default());
        params.rpm.set(rpm);
        params.load.set(0.7);
        params.airspeed_kts.set(ias);
        params.master.set(1.0);
        let mut d = Synth { params }.decoder();
        // Let the smoothed parameters settle.
        for _ in 0..SAMPLE_RATE {
            d.next();
        }
        d
    }

    fn rms(d: &mut Decoder, n: usize) -> f32 {
        let s: Vec<f32> = d.take(n).collect();
        assert!(s.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        (s.iter().map(|v| v * v).sum::<f32>() / n as f32).sqrt()
    }

    #[test]
    fn engine_is_audible_and_bounded() {
        let loud = rms(&mut decoder(2400.0, 0.0), 22_050);
        let off = rms(&mut decoder(0.0, 0.0), 22_050);
        assert!(loud > 0.03, "{loud}");
        assert!(off < 0.005, "{off}");
    }

    #[test]
    fn airflow_grows_with_speed() {
        let slow = rms(&mut decoder(0.0, 40.0), 22_050);
        let fast = rms(&mut decoder(0.0, 120.0), 22_050);
        assert!(fast > slow * 3.0, "{slow} {fast}");
    }
}

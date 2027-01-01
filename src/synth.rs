//! Original sound effects, made from noise and simple tones. They stand in
//! for the recordings that maps refer to by name but don't contain.

use std::f32::consts::TAU;

/// Samples per second.
pub const RATE: u32 = 44_100;

struct Maker {
    samples: Vec<f32>,
    seed: u32,
}

impl Maker {
    fn new(seconds: f32) -> Self {
        Maker {
            samples: vec![0.0; (seconds * RATE as f32) as usize],
            seed: 0x2545_F491,
        }
    }

    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// Adds noise from `start`, in seconds, fading by `fade` per second.
    /// `low` and `high` bound its pitch, in Hz.
    fn hiss(&mut self, start: f32, loud: f32, fade: f32, (low, high): (f32, f32)) {
        let weight = |hz: f32| 1.0 - (-TAU * hz / RATE as f32).exp();
        let (under, over) = (weight(high), weight(low));
        let (mut smooth, mut slow) = (0.0, 0.0);
        for i in (start * RATE as f32) as usize..self.samples.len() {
            let time = i as f32 / RATE as f32 - start;
            smooth += (self.noise() - smooth) * under;
            slow += (smooth - slow) * over;
            let rise = (time * 400.0).min(1.0);
            self.samples[i] += (smooth - slow) * loud * rise * (-time * fade).exp();
        }
    }

    /// Adds a tone that slides from one pitch to another over `slide`
    /// seconds. `rough` from 0 to 1 makes it less pure.
    fn tone(
        &mut self,
        start: f32,
        loud: f32,
        fade: f32,
        pitch: (f32, f32),
        slide: f32,
        rough: f32,
    ) {
        let mut turn = 0.0_f32;
        for i in (start * RATE as f32) as usize..self.samples.len() {
            let time = i as f32 / RATE as f32 - start;
            let along = (time / slide).min(1.0);
            turn += (pitch.0 + (pitch.1 - pitch.0) * along) / RATE as f32;
            let angle = turn * TAU;
            let extra = (angle * 2.0).sin() * 0.5 + (angle * 3.0).sin() * 0.33;
            let rise = (time * 300.0).min(1.0);
            self.samples[i] += (angle.sin() + extra * rough) * loud * rise * (-time * fade).exp();
        }
    }

    /// Shapes everything so far by a function of how far along it is.
    fn shape(&mut self, by: impl Fn(f32) -> f32) {
        let length = self.samples.len() as f32;
        for (i, sample) in self.samples.iter_mut().enumerate() {
            *sample *= by(i as f32 / length);
        }
    }

    /// Makes the loudest moment this loud, and the end silent.
    fn finish(mut self, loud: f32) -> Vec<f32> {
        let peak = self.samples.iter().fold(1e-6_f32, |m, s| m.max(s.abs()));
        let length = self.samples.len();
        for (i, sample) in self.samples.iter_mut().enumerate() {
            let left = (length - i) as f32 / RATE as f32;
            *sample *= loud / peak * (left * 100.0).min(1.0);
        }
        self.samples
    }
}

/// The effect for a sound file's name, without its folder or ending.
pub fn effect(name: &str) -> Option<Vec<f32>> {
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let sound = if has(&["shotgun", "gunshot"]) {
        let mut m = Maker::new(0.7);
        m.hiss(0.0, 1.0, 16.0, (150.0, 7000.0));
        m.hiss(0.0, 0.9, 6.0, (40.0, 700.0));
        m.tone(0.0, 0.5, 14.0, (140.0, 45.0), 0.12, 0.3);
        m.finish(0.95)
    } else if has(&["uuhhh", "ouch", "hurt"]) {
        let mut m = Maker::new(0.4);
        m.tone(0.0, 1.0, 5.0, (310.0, 130.0), 0.3, 1.0);
        m.hiss(0.0, 0.25, 9.0, (400.0, 2500.0));
        m.finish(0.7)
    } else if has(&["footstep", "minifigfoots"]) {
        // Two steps, going round.
        let mut m = Maker::new(0.64);
        for start in [0.0, 0.32] {
            m.hiss(start, 1.0, 45.0, (80.0, 1300.0));
            m.tone(start, 0.35, 50.0, (110.0, 70.0), 0.05, 0.0);
        }
        m.finish(0.45)
    } else if has(&["rocket whoosh", "launchingrocket"]) {
        let mut m = Maker::new(1.5);
        m.hiss(0.0, 1.0, 0.0, (200.0, 2200.0));
        m.hiss(0.0, 0.7, 0.0, (40.0, 300.0));
        m.finish(0.6)
    } else if has(&["swoosh", "whoosh", "swordlunge", "slingshot"]) {
        let mut m = Maker::new(0.3);
        m.hiss(0.0, 1.0, 0.0, (500.0, 3500.0));
        m.shape(|t| (t * std::f32::consts::PI).sin().powi(2));
        m.finish(0.45)
    } else if has(&["splat", "paintball"]) {
        let mut m = Maker::new(0.3);
        m.hiss(0.0, 1.0, 22.0, (120.0, 1800.0));
        m.hiss(0.05, 0.6, 30.0, (600.0, 4000.0));
        m.finish(0.65)
    } else if has(&["collide", "explo", "boom"]) {
        let mut m = Maker::new(1.4);
        m.hiss(0.0, 1.0, 4.0, (30.0, 900.0));
        m.hiss(0.0, 0.5, 12.0, (300.0, 5000.0));
        m.tone(0.0, 0.5, 6.0, (90.0, 30.0), 0.3, 0.2);
        m.finish(0.95)
    } else if has(&["swordslash", "unsheath", "pickaxe", "metal"]) {
        let mut m = Maker::new(0.4);
        m.hiss(0.0, 0.8, 60.0, (1000.0, 8000.0));
        for (pitch, loud) in [(1870.0, 0.5), (2790.0, 0.35), (4130.0, 0.2)] {
            m.tone(0.0, loud, 16.0, (pitch, pitch), 1.0, 0.0);
        }
        m.finish(0.5)
    } else if has(&["electronicping", "ping", "victory", "bell"]) {
        let mut m = Maker::new(0.5);
        m.tone(0.0, 1.0, 9.0, (1320.0, 1320.0), 1.0, 0.1);
        m.finish(0.5)
    } else if has(&["button", "click", "switch", "snap", "flashbulb"]) {
        let mut m = Maker::new(0.06);
        m.hiss(0.0, 0.8, 120.0, (800.0, 6000.0));
        m.tone(0.0, 0.6, 90.0, (900.0, 600.0), 0.03, 0.0);
        m.finish(0.5)
    } else if has(&["kerplunk", "jump"]) {
        let mut m = Maker::new(0.16);
        m.tone(0.0, 1.0, 20.0, (240.0, 520.0), 0.12, 0.2);
        m.finish(0.35)
    } else if has(&["hit", "land", "thud"]) {
        let mut m = Maker::new(0.2);
        m.hiss(0.0, 1.0, 40.0, (60.0, 900.0));
        m.tone(0.0, 0.8, 28.0, (130.0, 60.0), 0.08, 0.2);
        m.finish(0.6)
    } else {
        return None;
    };
    Some(sound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_can_be_heard() {
        let names = "shotgun uuhhh footsteps rocket_whoosh swoosh splat collide pickaxe ping button jump hit";
        for name in names.split(' ') {
            let sound = effect(&name.replace('_', " ")).unwrap();
            assert!(
                sound.iter().all(|s| s.is_finite() && s.abs() <= 1.0),
                "{name}"
            );
            let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32;
            assert!(power.sqrt() > 0.01, "{name} is too quiet: {}", power.sqrt());
            assert!(sound.last().unwrap().abs() < 0.01, "{name} would click");
        }
        assert!(effect("something else").is_none());
    }
}

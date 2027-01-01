//! Plays sounds: which ones are going, how loud they are from where the
//! camera is, and mixing them for the speakers.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use glam::Vec3;
use rodio::{ChannelCount, Decoder, SampleRate, Source};

use crate::camera::Camera;
use crate::reflect::Prop;
use crate::tree::{Id, Tree};
use rbx_dom_weak::types::Variant;

/// Samples per second.
const RATE: u32 = 44_100;

/// Full volume up to this far away, in studs, then fading with distance.
const NEAR: f32 = 12.0;
const FAR: f32 = 250.0;
/// The most sounds to mix at once. The loudest win.
const MOST: usize = 32;
/// The biggest sound file to read.
const BIGGEST: u64 = 30_000_000;

type Clip = Arc<[f32]>;

/// What a sound belongs to, so it can be stopped or started again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Object(Id),
    Steps,
    Once(u64),
}

/// A sound that's going, as far as the world knows.
struct Voice {
    key: Key,
    clip: Clip,
    /// Seconds into the clip.
    at: f32,
    paused: bool,
    looped: bool,
    pitch: f32,
    volume: f32,
    spot: Option<Vec3>,
}

/// A sound that's going, as far as the speakers know.
struct Playing {
    key: Key,
    clip: Clip,
    at: f64,
    pitch: f64,
    looped: bool,
    /// Left and right, now and soon. Sudden changes would crackle.
    now: [f32; 2],
    wanted: [f32; 2],
    ending: bool,
}

#[derive(Default)]
struct Mix {
    playing: Vec<Playing>,
    /// Samples left before going quiet because the world has stopped.
    patience: u32,
}

/// The mixed sound, to hand to the speakers.
#[derive(Clone, Default)]
pub struct Mixer(Arc<Mutex<Mix>>);

impl Mixer {
    /// Mixes the next stretch of left and right samples.
    pub fn render(&self, out: &mut [f32]) {
        out.fill(0.0);
        // After a panic elsewhere, silence is the least of the problems.
        let Ok(mut mix) = self.0.lock() else { return };
        let frames = (out.len() / 2) as u32;
        if mix.patience < frames {
            return;
        }
        mix.patience -= frames;
        for voice in &mut mix.playing {
            let length = voice.clip.len() as f64;
            for frame in out.as_chunks_mut::<2>().0 {
                if voice.at >= length {
                    if !voice.looped {
                        voice.ending = true;
                        break;
                    }
                    voice.at %= length;
                }
                let (i, part) = (voice.at as usize, voice.at.fract() as f32);
                let after = voice.clip.get(i + 1).copied();
                let after = after.unwrap_or(if voice.looped { voice.clip[0] } else { 0.0 });
                let sample = voice.clip[i] + (after - voice.clip[i]) * part;
                for ((out, now), wanted) in frame.iter_mut().zip(&mut voice.now).zip(voice.wanted) {
                    *now += (wanted - *now) * 0.005;
                    *out += sample * *now;
                }
                voice.at += voice.pitch;
            }
        }
        let faded = |v: &Playing| v.now[0].max(v.now[1]) < 0.001;
        mix.playing
            .retain(|v| !v.ending || (v.at < v.clip.len() as f64 && !faded(v)));
        for sample in out {
            // Squash peaks gently instead of cutting them off.
            *sample = sample.tanh();
        }
    }
}

/// Feeds a mixer to the audio library.
struct Feed {
    mixer: Mixer,
    block: Vec<f32>,
    next: usize,
}

impl Iterator for Feed {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.next == self.block.len() {
            self.mixer.render(&mut self.block);
            self.next = 0;
        }
        self.next += 1;
        Some(self.block[self.next - 1])
    }
}

impl Source for Feed {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).expect("two isn't zero")
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).expect("the rate isn't zero")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Keeps the speakers going until dropped.
pub struct Speakers(#[allow(dead_code)] rodio::MixerDeviceSink);

pub fn open_speakers(mixer: Mixer) -> Result<Speakers, Box<dyn std::error::Error>> {
    let mut sink = rodio::DeviceSinkBuilder::open_default_sink()?;
    sink.log_on_drop(false);
    sink.mixer().add(Feed {
        mixer,
        block: vec![0.0; 512],
        next: 512,
    });
    Ok(Speakers(sink))
}

/// Plays recordings from a folder, for scripts and for the engine itself.
#[derive(Default)]
pub struct SoundBoard {
    voices: Vec<Voice>,
    clips: HashMap<String, Option<Clip>>,
    /// The sounds for two materials meeting.
    bumps: HashMap<(&'static str, &'static str), Vec<Clip>>,
    /// How many bumps may still start during this step.
    bumps_left: usize,
    /// Where to look for recordings.
    pub folder: Option<PathBuf>,
    mixer: Option<Mixer>,
    count: u64,
    /// How long the player has been off the ground, in seconds.
    airborne: f32,
}

impl SoundBoard {
    /// Starts sending sounds to a mixer.
    pub fn mixer(&mut self) -> Mixer {
        self.mixer.get_or_insert_default().clone()
    }

    pub fn is_busy(&self) -> bool {
        self.voices.iter().any(|v| !v.paused)
    }

    /// Finds the recording for an address. There are none until someone adds
    /// them, so without one it stays silent.
    fn clip(&mut self, address: &str) -> Option<Clip> {
        if let Some(known) = self.clips.get(address) {
            return known.clone();
        }
        let name = file_name(address);
        // The classic name for the engine's own footsteps.
        let classic = (name == "footsteps").then_some("bfsl-minifigfoots1");
        let clip = self.recording(&name).or_else(|| self.recording(classic?));
        // Maps use addresses, and the engine's own sounds are plain names.
        if clip.is_none() && address != name {
            let wanted = "wav, .mp3 or .ogg";
            println!(
                "No sound for {address:?}. To add one, put {name}.{wanted} in the sounds folder next to the map."
            );
        }
        let clip: Option<Clip> = clip.filter(|c| !c.is_empty()).map(Into::into);
        self.clips.insert(address.to_string(), clip.clone());
        clip
    }

    fn recording(&self, name: &str) -> Option<Vec<f32>> {
        let files = std::fs::read_dir(self.folder.as_ref()?).ok()?;
        let path = files.flatten().map(|f| f.path()).find(|path| {
            let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase());
            let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase());
            matches!(ending.as_deref(), Some("wav" | "mp3" | "ogg"))
                && stem.as_deref() == Some(name)
        })?;
        match read(&path) {
            Ok(samples) => Some(louder(samples)),
            Err(e) => {
                eprintln!("note: can't play {}: {e}", path.display());
                None
            }
        }
    }

    /// Starts a `Sound`, or carries on if it was paused.
    pub fn play(&mut self, tree: &Tree, id: Id) {
        let key = Key::Object(id);
        if let Some(voice) = self.voices.iter_mut().find(|v| v.key == key)
            && voice.paused
        {
            voice.paused = false;
            return;
        }
        self.stop(id);
        let address = tree.prop(id, "SoundId").and_then(address);
        let Some(address) = address.filter(|a| !a.is_empty()) else {
            return;
        };
        if let Some(clip) = self.clip(&address) {
            let mut voice = Voice::new(key, clip);
            voice.follow(tree, id);
            self.voices.push(voice);
        }
    }

    pub fn pause(&mut self, id: Id) {
        for voice in &mut self.voices {
            voice.paused |= voice.key == Key::Object(id);
        }
    }

    pub fn stop(&mut self, id: Id) {
        self.silence(Key::Object(id));
    }

    fn silence(&mut self, key: Key) {
        self.voices.retain(|v| v.key != key);
        // Starting again must not be mistaken for carrying on.
        if let Some(Mixer(mix)) = &self.mixer
            && let Ok(mut mix) = mix.lock()
        {
            for old in mix.playing.iter_mut().filter(|p| p.key == key) {
                (old.ending, old.wanted) = (true, [0.0; 2]);
                self.count += 1;
                old.key = Key::Once(self.count);
            }
        }
    }

    pub fn is_playing(&self, id: Id) -> bool {
        let key = Key::Object(id);
        self.voices.iter().any(|v| v.key == key && !v.paused)
    }

    /// Plays one of the engine's own effects once.
    pub fn effect(&mut self, name: &str, volume: f32) {
        self.count += 1;
        let key = Key::Once(self.count);
        if let Some(clip) = self.clip(name) {
            let voice = Voice {
                volume,
                ..Voice::new(key, clip)
            };
            self.voices.push(voice);
        }
    }

    /// Plays two parts bumping into each other, changing speed by `force`
    /// studs per second.
    pub fn bump(&mut self, (a, b): (&'static str, &'static str), spot: Vec3, force: f32) {
        const SOFTEST: f32 = 12.0;
        if force < SOFTEST || self.bumps_left == 0 {
            return;
        }
        self.bumps_left -= 1;
        if !self.bumps.contains_key(&(a, b)) {
            // Files are named in either order, with up to three of each.
            let mut names = vec![format!("{a}{b}"), format!("{b}{a}")];
            if a == b {
                names.push(a.to_string());
            }
            let found: Vec<Clip> = names
                .iter()
                .flat_map(|name| ["", "2", "3"].map(|end| format!("{name}{end}")))
                .filter_map(|name| self.recording(&name))
                .filter(|clip| !clip.is_empty())
                .map(Into::into)
                .collect();
            self.bumps.insert((a, b), found);
        }
        let clips = &self.bumps[&(a, b)];
        self.count += 1;
        let Some(clip) = clips.get(self.count as usize % clips.len().max(1)) else {
            return;
        };
        self.voices.push(Voice {
            volume: (force / 80.0).clamp(0.15, 0.8),
            spot: Some(spot),
            ..Voice::new(Key::Once(self.count), clip.clone())
        });
    }

    /// The sounds the player's own character makes.
    pub fn character(&mut self, moving: bool, grounded: bool, jumping: bool, seconds: f32) {
        if grounded {
            if self.airborne > 0.3 {
                self.effect("land", 0.4);
            }
            self.airborne = 0.0;
        } else {
            if jumping && self.airborne == 0.0 {
                self.effect("jump", 0.5);
            }
            self.airborne += seconds;
        }
        let stepping = self.voices.iter().any(|v| v.key == Key::Steps);
        if moving && grounded {
            if !stepping && let Some(clip) = self.clip("footsteps") {
                self.voices.push(Voice {
                    looped: true,
                    volume: 0.35,
                    ..Voice::new(Key::Steps, clip)
                });
            }
        } else if stepping {
            self.silence(Key::Steps);
        }
    }

    pub fn stop_steps(&mut self) {
        self.silence(Key::Steps);
    }

    /// Moves time forward, and tells the mixer how everything sounds from
    /// the camera.
    pub fn step(&mut self, tree: &Tree, ear: Option<&Camera>, seconds: f32) {
        for voice in &mut self.voices {
            if let Key::Object(id) = voice.key {
                voice.follow(tree, id);
            }
            if !voice.paused {
                voice.at += seconds * voice.pitch;
            }
        }
        self.voices.retain(|voice| {
            let here = match voice.key {
                // Taking a sound out of the game stops it.
                Key::Object(id) => tree.is_descendant_of(id, tree.root()),
                _ => true,
            };
            here && (voice.looped || voice.at < voice.clip.len() as f32 / RATE as f32)
        });
        self.bumps_left = 3;
        let Some(Mixer(mix)) = &self.mixer else {
            return;
        };
        let Ok(mut mix) = mix.lock() else { return };
        mix.patience = RATE / 2;
        let mut heard: Vec<(&Voice, [f32; 2])> = self
            .voices
            .iter()
            .filter(|v| !v.paused)
            .map(|v| (v, loudness(v, ear)))
            .filter(|(_, [left, right])| left.max(*right) > 0.002)
            .collect();
        heard.sort_by(|a, b| (b.1[0] + b.1[1]).total_cmp(&(a.1[0] + a.1[1])));
        heard.truncate(MOST);
        let keys: HashSet<Key> = heard.iter().map(|(v, _)| v.key).collect();
        for old in &mut mix.playing {
            if !keys.contains(&old.key) {
                // One-off sounds are left to finish by themselves.
                let over = matches!(old.key, Key::Once(_)) && !old.ending;
                if !over {
                    (old.ending, old.wanted) = (true, [0.0; 2]);
                }
            }
        }
        for (voice, wanted) in heard {
            let pitch = f64::from(voice.pitch);
            let known = mix.playing.iter_mut().find(|p| p.key == voice.key);
            if let Some(known) = known {
                (known.wanted, known.pitch, known.looped) = (wanted, pitch, voice.looped);
                known.ending = false;
            } else {
                // Just started, or just came within hearing.
                let late = voice.at - seconds * voice.pitch;
                mix.playing.push(Playing {
                    key: voice.key,
                    clip: voice.clip.clone(),
                    at: f64::from(late.max(0.0)) * f64::from(RATE),
                    pitch,
                    looped: voice.looped,
                    now: wanted,
                    wanted,
                    ending: false,
                });
            }
        }
    }
}

impl Voice {
    fn new(key: Key, clip: Clip) -> Self {
        Voice {
            key,
            clip,
            at: 0.0,
            paused: false,
            looped: false,
            pitch: 1.0,
            volume: 0.5,
            spot: None,
        }
    }

    /// Keeps up with the `Sound` it came from, which scripts may change.
    fn follow(&mut self, tree: &Tree, id: Id) {
        self.looped = tree.flag(id, "Looped", false);
        self.volume = tree.number(id, "Volume").clamp(0.0, 1.0);
        let pitch = tree.number(id, "PlaybackSpeed");
        self.pitch = pitch.clamp(0.05, 8.0);
        self.spot = tree
            .parent(id)
            .and_then(|parent| tree.part(parent))
            .map(|part| part.position);
    }
}

/// How loud a sound is in each ear.
fn loudness(voice: &Voice, ear: Option<&Camera>) -> [f32; 2] {
    let (Some(spot), Some(ear)) = (voice.spot, ear) else {
        return [voice.volume; 2];
    };
    let away = spot - ear.position;
    let distance = away.length();
    if distance > FAR {
        return [0.0; 2];
    }
    let volume = voice.volume * NEAR / distance.max(NEAR);
    // Close by, it's all around.
    let side = away.dot(ear.right()) / distance.max(NEAR) * 0.7;
    [
        volume * (1.0 - side.max(0.0)),
        volume * (1.0 + side.min(0.0)),
    ]
}

/// The name of an address's file, without its folder or ending, or the
/// number for one on the web.
fn file_name(address: &str) -> String {
    let address = address.to_lowercase();
    if let Some((_, number)) = address
        .rsplit_once("id=")
        .or(address.split_once("assetid://"))
    {
        return number.chars().take_while(char::is_ascii_digit).collect();
    }
    let name = address.rsplit(['/', '\\']).next().unwrap_or_default();
    let known = [".wav", ".mp3", ".ogg"];
    let stem = known.iter().find_map(|end| name.strip_suffix(end));
    stem.unwrap_or(name).to_string()
}

fn address(prop: &Prop) -> Option<String> {
    match prop {
        Prop::Value(Variant::String(address)) => Some(address.clone()),
        Prop::Value(Variant::Content(content)) => content.as_uri().map(Into::into),
        Prop::Value(Variant::ContentId(address)) => Some(address.as_str().to_string()),
        _ => None,
    }
}

/// Brings up recordings that are too quiet to hear next to the others.
fn louder(mut samples: Vec<f32>) -> Vec<f32> {
    const ENOUGH: f32 = 0.45;
    const MOST: f32 = 12.0;
    let peak = samples.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    if peak > 0.0 && peak < ENOUGH {
        let gain = (ENOUGH / peak).min(MOST);
        samples.iter_mut().for_each(|s| *s *= gain);
    }
    samples
}

/// What a part sounds like it's made of.
pub fn material(tree: &Tree, id: Id) -> &'static str {
    let number = match tree.prop(id, "Material") {
        Some(Prop::Value(Variant::Enum(value))) => value.to_u32(),
        _ => 256,
    };
    match number {
        512..=528 => "wood",
        784..=880 => "stone",
        1040..=1088 => "metal",
        1280..=1296 => "grass",
        1536 => "ice",
        _ => "plastic",
    }
}

/// Reads a sound file as one channel at the mixer's rate.
fn read(path: &std::path::Path) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > BIGGEST {
        return Err("the file is too big".into());
    }
    let sound = Decoder::try_from(file)?;
    let channels = usize::from(sound.channels().get());
    let step = f64::from(sound.sample_rate().get()) / f64::from(RATE);
    let samples: Vec<f32> = sound.collect();
    let mono: Vec<f32> = samples
        .chunks_exact(channels)
        .map(|c| c.iter().sum::<f32>() / channels as f32)
        .collect();
    let length = (mono.len() as f64 / step) as usize;
    let at = |i: usize| {
        let spot = i as f64 * step;
        let (before, part) = (mono[spot as usize], spot.fract() as f32);
        let after = mono.get(spot as usize + 1).copied().unwrap_or(0.0);
        before + (after - before) * part
    };
    Ok((0..length).map(at).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let same = [
            ("rbxasset://sounds\\Splat.wav", "splat"),
            ("rbxasset://sounds/Rocket whoosh 01.wav", "rocket whoosh 01"),
            ("http://www.roblox.com/asset/?id=12221967&v=1", "12221967"),
            ("rbxassetid://42", "42"),
            ("../../secret", "secret"),
        ];
        for (address, name) in same {
            assert_eq!(file_name(address), name);
        }
    }
}

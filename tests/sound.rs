use brickwright::Engine;
use brickwright::camera::Camera;
use brickwright::sound::Mixer;
use glam::Vec3;
use std::path::PathBuf;

fn run(engine: &Engine, source: &str) {
    if let Err(e) = engine.run("test", source) {
        panic!("{e}");
    }
}

/// Plays for a while, and returns how loud the left and right sides were.
fn listen(engine: &Engine, mixer: &Mixer, seconds: f32) -> [f32; 2] {
    let (mut power, mut count) = ([0.0; 2], 0);
    for _ in 0..(seconds * 60.0) as u32 {
        engine.step(1.0 / 60.0);
        let mut out = [0.0; 1470];
        mixer.render(&mut out);
        for frame in out.as_chunks::<2>().0 {
            power[0] += frame[0] * frame[0];
            power[1] += frame[1] * frame[1];
            count += 1;
        }
    }
    power.map(|p| (p / count as f32).sqrt())
}

/// A sound file, at half the usual rate.
fn wav(samples: &[i16]) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(22_050_u32.to_le_bytes());
    out.extend(44_100_u32.to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(size.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

/// A folder of beeps, which goes away afterwards.
struct Beeps(PathBuf);

impl Beeps {
    fn new(engine: &Engine, test: &str, files: &[(&str, f32)]) -> Self {
        let name = format!("brickwright-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).unwrap();
        for (name, seconds) in files {
            let beep = |i| ((i as f32 * 0.125).sin() * 16_000.0) as i16;
            let samples: Vec<i16> = (0..(seconds * 22_050.0) as i32).map(beep).collect();
            std::fs::write(folder.join(name).with_extension("wav"), wav(&samples)).unwrap();
        }
        engine.set_sound_folder(folder.clone());
        Beeps(folder)
    }
}

impl Drop for Beeps {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn world() -> (Engine, Mixer) {
    let engine = Engine::new().unwrap();
    let mixer = engine.mixer();
    let (position, yaw, pitch) = (Vec3::ZERO, 0.0, 0.0);
    engine.set_camera(&Camera {
        position,
        yaw,
        pitch,
    });
    run(
        &engine,
        "p = Instance.new('Part', workspace) p.Anchored = true p.Position = Vector3.new(40, 0, 0)
        s = Instance.new('Sound', p) s.Volume = 1 s.SoundId = 'rbxasset://sounds/splat.wav'",
    );
    (engine, mixer)
}

#[test]
fn sounds_come_from_where_they_are() {
    let (engine, mixer) = world();
    let _beeps = Beeps::new(&engine, "place", &[("splat", 0.3)]);
    assert_eq!(listen(&engine, &mixer, 0.2), [0.0; 2]);
    run(&engine, "s:Play() assert(s.IsPlaying)");
    let [left, right] = listen(&engine, &mixer, 0.2);
    assert!(right > left * 1.5 && left > 0.0005, "{left} {right}");
    listen(&engine, &mixer, 0.5);
    run(&engine, "assert(not s.IsPlaying)");
    assert_eq!(listen(&engine, &mixer, 0.2), [0.0; 2]);
    run(&engine, "p.Position = Vector3.new(400, 0, 0) s:Play()");
    assert_eq!(listen(&engine, &mixer, 0.2), [0.0; 2], "too far to hear");
}

#[test]
fn loops_pause_stop_and_go_with_their_part() {
    let (engine, mixer) = world();
    let _beeps = Beeps::new(&engine, "loop", &[("splat", 0.3)]);
    run(&engine, "s.Looped = true s:play()");
    listen(&engine, &mixer, 2.0);
    assert!(listen(&engine, &mixer, 0.5)[1] > 0.001);
    run(&engine, "s:pause() assert(not s.isPlaying)");
    listen(&engine, &mixer, 0.3);
    assert_eq!(listen(&engine, &mixer, 0.5), [0.0; 2]);
    run(&engine, "s:play()");
    assert!(listen(&engine, &mixer, 0.5)[1] > 0.001);
    run(&engine, "p.Parent = nil");
    listen(&engine, &mixer, 0.3);
    assert_eq!(listen(&engine, &mixer, 0.5), [0.0; 2]);
    run(
        &engine,
        "p.Parent = workspace s:play() s:stop() assert(not s.IsPlaying)",
    );
}

#[test]
fn recordings_play_as_they_are() {
    let (engine, mixer) = world();
    let folder = std::env::temp_dir().join(format!("brickwright-sounds-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    // One second at a steady level.
    std::fs::write(folder.join("Splat.WAV"), wav(&[16_384; 22_050])).unwrap();
    engine.set_sound_folder(folder.clone());
    run(&engine, "p.Position = Vector3.new(0, 0, -5) s:Play()");
    let [left, right] = listen(&engine, &mixer, 0.8);
    std::fs::remove_dir_all(&folder).unwrap();
    let wanted = 0.5_f32.tanh();
    assert!(
        (left - wanted).abs() < 0.02 && (right - wanted).abs() < 0.02,
        "{left} {right}"
    );
    run(&engine, "assert(s.IsPlaying)");
    listen(&engine, &mixer, 0.4);
    run(&engine, "assert(not s.IsPlaying)");
}

#[test]
fn walking_jumping_and_dying_make_noise() {
    let engine = Engine::new().unwrap();
    let mixer = engine.mixer();
    let files = ["footsteps", "jump", "land", "uuhhh"].map(|name| (name, 0.3));
    let _beeps = Beeps::new(&engine, "walk", &files);
    run(
        &engine,
        "local p = Instance.new('Part', workspace) p.Anchored = true p.Size = Vector3.new(400, 2, 400)",
    );
    engine.join();
    listen(&engine, &mixer, 2.0);
    let quiet = listen(&engine, &mixer, 0.5);
    assert_eq!(quiet, [0.0; 2]);
    engine.control(Vec3::X, false);
    assert!(listen(&engine, &mixer, 0.7)[0] > 0.005);
    engine.control(Vec3::ZERO, false);
    listen(&engine, &mixer, 0.4);
    assert_eq!(listen(&engine, &mixer, 0.3), [0.0; 2]);
    engine.control(Vec3::ZERO, true);
    assert!(listen(&engine, &mixer, 0.15)[0] > 0.005);
    engine.control(Vec3::ZERO, false);
    listen(&engine, &mixer, 2.0);
    run(
        &engine,
        "game.Players.LocalPlayer.Character.Humanoid.Health = 0",
    );
    assert!(listen(&engine, &mixer, 0.3)[0] > 0.005);
}

#[test]
fn sounds_in_map_files_work() {
    let engine = Engine::new().unwrap();
    let mixer = engine.mixer();
    let _beeps = Beeps::new(&engine, "map", &[("collide", 1.4)]);
    let file = r#"<roblox version="4"><Item class="Part" referent="A"><Properties><string name="Name">Gun</string><bool name="Anchored">true</bool></Properties>
        <Item class="Sound" referent="B"><Properties><string name="Name">Fire</string><Content name="SoundId"><url>rbxasset://sounds/collide.wav</url></Content>
        <float name="Volume">1</float><float name="Pitch">2</float></Properties></Item></Item></roblox>"#;
    engine.load_place(file.as_bytes()).unwrap();
    run(
        &engine,
        "s = workspace.Gun.Fire assert(s.SoundId == 'rbxasset://sounds/collide.wav', s.SoundId) assert(s.Pitch == 2, s.Pitch) s:Play()",
    );
    assert!(listen(&engine, &mixer, 0.3)[0] > 0.01);
    // Twice as fast, so over in half the time.
    listen(&engine, &mixer, 0.5);
    run(&engine, "assert(not s.IsPlaying)");
}

#[test]
fn falling_bricks_make_noise_once() {
    let engine = Engine::new().unwrap();
    let mixer = engine.mixer();
    let _beeps = Beeps::new(&engine, "bump", &[("stonewood2", 0.3)]);
    run(
        &engine,
        "local g = Instance.new('Part', workspace) g.Anchored = true g.Size = Vector3.new(50, 2, 50) g.Material = 'Slate'
        b = Instance.new('Part', workspace) b.Size = Vector3.new(4, 2, 2) b.Position = Vector3.new(0, 20, 0) b.Material = 'Wood'
        workspace.Changed:connect(function() end)",
    );
    assert_eq!(listen(&engine, &mixer, 0.3), [0.0; 2], "still falling");
    assert!(listen(&engine, &mixer, 0.5)[0] > 0.005, "landed");
    listen(&engine, &mixer, 2.0);
    assert_eq!(listen(&engine, &mixer, 1.0), [0.0; 2], "lying still");
}

#[test]
fn silent_until_sounds_are_added() {
    let (engine, mixer) = world();
    run(
        &engine,
        "floor = Instance.new('Part', workspace) floor.Anchored = true floor.Size = Vector3.new(400, 2, 400)
        brick = Instance.new('Part', workspace) brick.CFrame = CFrame.new(5, 30, 5)
        s.SoundId = 'rbxasset://sounds/swordslash.wav' s:Play() assert(not s.IsPlaying)",
    );
    engine.join();
    engine.control(Vec3::X, true);
    assert_eq!(listen(&engine, &mixer, 2.0), [0.0; 2]);
    run(
        &engine,
        "game.Players.LocalPlayer.Character.Humanoid.Health = 0",
    );
    assert_eq!(listen(&engine, &mixer, 1.0), [0.0; 2]);
}

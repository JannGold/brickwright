use std::error::Error;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use brickwright::{Engine, place, render, window};

const USAGE: &str = "\
usage: brickwright <file>                                 play in a window
       brickwright <file> --view                          look without running anything
       brickwright <file> --no-window                     text output only
       brickwright <file> --screenshot <out.png> [seconds]
<file> is a Lua script or a place or model file (.rbxl, .rbxlx, .rbxm, .rbxmx)";

const CONTROLS: &str = "\
WASD to walk, Space to jump, hold the right mouse button to look around,
or press Shift to lock the mouse for aiming, scroll to zoom (all the way in for first person),
1 to 0 to take out gear and click to use it, / to chat, F to switch between walking and flying, Esc to quit.
Walk into a tool on the ground to pick it up, and press Backspace to drop what you're holding.
With nothing taken out, hold the left mouse button to drag loose things.
Walk into a seat to sit, drive with WASD or the arrow keys, and press Space to get out";

const FRAME: Duration = Duration::from_micros(16_667);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [file] if !file.starts_with('-') => open(file, true).and_then(|engine| {
            // Somewhere to stand is needed first.
            if !engine.parts().is_empty() {
                engine.join();
                println!("{CONTROLS}");
            }
            window::show(engine)
        }),
        [file, "--view"] => open(file, false).and_then(window::show),
        [file, "--no-window"] => open(file, true).map(|engine| {
            let mut last = Instant::now();
            while engine.is_busy() {
                std::thread::sleep(FRAME);
                let now = Instant::now();
                engine.step((now - last).as_secs_f64());
                last = now;
            }
        }),
        [file, "--screenshot", image] => screenshot(file, image, "0"),
        [file, "--screenshot", image, seconds] => screenshot(file, image, seconds),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Loads a script or place. With `live` off, nothing runs or moves.
fn open(file: &str, live: bool) -> Result<Engine, Box<dyn Error>> {
    let explain = |e: &dyn std::fmt::Display| format!("{file}: {e}");
    let bytes = std::fs::read(file).map_err(|e| explain(&e))?;
    let engine = Engine::new()?;
    engine.set_sound_folder(Path::new(file).with_file_name("sounds"));
    if place::is_place(&bytes) {
        let summary = engine.load_place(&bytes).map_err(|e| explain(&e))?;
        println!("{summary}");
        if live {
            engine.start_scripts(&summary.scripts);
        }
    } else {
        let source =
            String::from_utf8(bytes).map_err(|_| explain(&"not a Lua script or a place file"))?;
        engine.run(file, &source)?;
    }
    if !live {
        engine.freeze();
    }
    Ok(engine)
}

/// Saves a picture of the world after `seconds` of simulated time.
fn screenshot(file: &str, image: &str, seconds: &str) -> Result<(), Box<dyn Error>> {
    let seconds: f64 = seconds.parse().map_err(|_| USAGE)?;
    let engine = open(file, true)?;
    for _ in 0..(seconds / FRAME.as_secs_f64()) as u64 {
        engine.step(FRAME.as_secs_f64());
    }
    render::screenshot(
        &engine.looks(false),
        &engine.hud(render::SCREENSHOT),
        engine.daylight(),
        &engine.camera(),
        Path::new(image),
    )
}

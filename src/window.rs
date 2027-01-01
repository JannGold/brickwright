//! The window: input, the camera, and putting frames on screen.

use std::collections::HashSet;
use std::error::Error;
use std::sync::Arc;
use std::time::Instant;

use glam::{Vec2, Vec3};
use wgpu::CurrentSurfaceTexture as Frame;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::camera::Camera;
use crate::render::Renderer;
use crate::script::Engine;
use crate::sound;
use crate::tree::Look;

const SPEED: f32 = 30.0;
const FAST: f32 = 4.0;
/// How far the camera can be from the player, in studs. Closer than
/// `FIRST_PERSON` hides the body.
const ZOOM: (f32, f32) = (0.5, 100.0);
const FIRST_PERSON: f32 = 1.5;
/// How much of the distance each notch of the wheel covers.
const ZOOM_STEP: f32 = 0.85;
/// How fast the arrow keys turn the camera, in radians per second.
const TURN_SPEED: f32 = 2.0;
/// How far to the side the camera goes while the mouse is locked, in studs.
const SHOULDER: f32 = 3.0;

/// Opens a window onto the engine's world, keeps its scripts running, and
/// returns when the window closes.
pub fn show(engine: Engine) -> Result<(), Box<dyn Error>> {
    // Without speakers, play on in silence.
    let speakers = sound::open_speakers(engine.mixer());
    if let Err(e) = &speakers {
        eprintln!("note: no sound: {e}");
    }
    let mut app = App::new(engine);
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct App {
    engine: Engine,
    camera: Camera,
    view: Option<View>,
    keys: HashSet<KeyCode>,
    looking: bool,
    /// Whether the mouse turns the player without holding a button.
    locked: bool,
    first_person: bool,
    /// Whether the window has hold of the mouse.
    captured: bool,
    focused: bool,
    /// Whether the camera moves freely instead of following the player.
    flying: bool,
    zoom: f32,
    cursor: Vec2,
    /// What the title bar shows.
    health: Option<(i32, i32)>,
    /// When the previous frame was drawn, if something was changing then.
    last_frame: Option<Instant>,
    error: Option<Box<dyn Error>>,
}

struct View {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
}

impl View {
    fn open(
        event_loop: &ActiveEventLoop,
        parts: &[Look],
        eye: Vec3,
    ) -> Result<Self, Box<dyn Error>> {
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title("Brickwright")
                    .with_inner_size(LogicalSize::new(1280, 720)),
            )?,
        );
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(
                Box::new(event_loop.owned_display_handle()),
            ));
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("this GPU can't draw to the window")?;
        // The shader works directly in display colours, so avoid formats
        // that would convert them again.
        let formats = surface.get_capabilities(&adapter).formats;
        if let Some(plain) = formats.into_iter().find(|f| {
            matches!(
                f,
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
            )
        }) {
            config.format = plain;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        let renderer = Renderer::new(
            &adapter,
            config.format,
            (config.width, config.height),
            parts,
            eye,
        )?;
        surface.configure(&renderer.device, &config);
        Ok(View {
            window,
            surface,
            config,
            renderer,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        // Minimized windows can report a size of zero.
        if width == 0 || height == 0 {
            return;
        }
        (self.config.width, self.config.height) = (width, height);
        self.surface.configure(&self.renderer.device, &self.config);
        self.renderer.resize((width, height));
        self.window.request_redraw();
    }

    fn draw(&self, camera: &Camera) -> Result<(), Box<dyn Error>> {
        let (frame, stale) = match self.surface.get_current_texture() {
            Frame::Success(frame) => (frame, false),
            Frame::Suboptimal(frame) => (frame, true),
            Frame::Outdated => {
                self.surface.configure(&self.renderer.device, &self.config);
                self.window.request_redraw();
                return Ok(());
            }
            Frame::Timeout => {
                self.window.request_redraw();
                return Ok(());
            }
            // Scripts carry on while hidden, but with no screen to pace the
            // loop it would spin.
            Frame::Occluded => {
                std::thread::sleep(std::time::Duration::from_millis(16));
                return Ok(());
            }
            Frame::Lost => return Err("lost the connection to the window's surface".into()),
            Frame::Validation => return Err("the GPU rejected the frame".into()),
        };
        self.renderer
            .draw(&frame.texture.create_view(&Default::default()), camera);
        self.window.pre_present_notify();
        self.renderer.queue.present(frame);
        if stale {
            self.surface.configure(&self.renderer.device, &self.config);
        }
        Ok(())
    }

    fn capture_mouse(&self, on: bool) {
        // Not every system supports both modes, and looking around still
        // works without either, so failure is fine.
        if on {
            let _ = self
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined));
        } else {
            let _ = self.window.set_cursor_grab(CursorGrabMode::None);
        }
        self.window.set_cursor_visible(!on);
    }
}

impl App {
    fn new(engine: Engine) -> Self {
        let mut camera = engine.camera();
        let playing = engine.player_head();
        if let Some((_, yaw)) = playing {
            (camera.yaw, camera.pitch) = (yaw, -0.25);
        }
        App {
            engine,
            camera,
            view: None,
            keys: HashSet::new(),
            looking: false,
            locked: false,
            first_person: false,
            captured: false,
            focused: true,
            flying: playing.is_none(),
            zoom: 14.0,
            cursor: Vec2::ZERO,
            health: None,
            last_frame: None,
            error: None,
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: Box<dyn Error>) {
        self.error = Some(error);
        event_loop.exit();
    }

    fn movement(&self) -> Vec3 {
        let axis = |plus, minus| {
            f32::from(u8::from(self.keys.contains(&plus)))
                - f32::from(u8::from(self.keys.contains(&minus)))
        };
        Vec3::new(
            axis(KeyCode::KeyD, KeyCode::KeyA),
            axis(KeyCode::KeyE, KeyCode::KeyQ),
            axis(KeyCode::KeyW, KeyCode::KeyS),
        )
    }

    /// Whether the mouse turns the player, with the aim in the middle.
    fn steering(&self) -> bool {
        !self.flying && (self.locked || self.first_person) && self.engine.player_head().is_some()
    }

    /// Takes hold of the mouse or lets it go, as needed.
    fn update_mouse(&mut self) {
        let steering = self.steering() && !self.engine.is_typing();
        let wanted = self.focused && (self.looking || steering);
        let Some(view) = &self.view else {
            self.captured = wanted;
            return;
        };
        if wanted != self.captured {
            self.captured = wanted;
            view.capture_mouse(wanted);
            if !wanted {
                // It may have wandered off while hidden.
                let spot = PhysicalPosition::new(self.cursor.x, self.cursor.y);
                let _ = view.window.set_cursor_position(spot);
            }
        }
        view.window
            .set_cursor_visible(!wanted && !self.engine.is_aiming());
    }

    /// Where on the screen the player is pointing.
    fn aim(&self) -> Vec2 {
        if self.steering() {
            self.screen() / 2.0
        } else {
            self.cursor
        }
    }

    fn point(&self) {
        let aim = self.aim();
        let way = self.camera.ray(aim, self.screen());
        self.engine.point(self.camera.position, way, aim);
    }

    /// The size of the picture, in pixels.
    fn screen(&self) -> Vec2 {
        let size = self
            .view
            .as_ref()
            .map(|v| (v.config.width, v.config.height));
        size.map_or(Vec2::new(1280.0, 720.0), |(w, h)| {
            Vec2::new(w as f32, h as f32)
        })
    }

    /// Moves everything forward in time. Returns whether the camera is
    /// inside the player's head.
    fn advance(&mut self, seconds: f32, movement: Vec3) -> bool {
        if self.flying {
            let fast = self.keys.contains(&KeyCode::ShiftLeft);
            let speed = if fast { SPEED * FAST } else { SPEED };
            self.camera.fly(movement, speed * seconds);
            self.engine.control(Vec3::ZERO, false);
            self.engine.face(None);
        } else {
            // The arrow keys turn the camera, too.
            let turn = f32::from(u8::from(self.keys.contains(&KeyCode::ArrowLeft)))
                - f32::from(u8::from(self.keys.contains(&KeyCode::ArrowRight)));
            // They steer instead when driving.
            let held = |key| f32::from(u8::from(self.keys.contains(&key)));
            let driving = self.engine.is_driving();
            let (mut across, mut along) = (movement.x, movement.z);
            if driving {
                across -= turn;
                along += held(KeyCode::ArrowUp) - held(KeyCode::ArrowDown);
            } else {
                self.camera.yaw += turn * TURN_SPEED * seconds;
            }
            self.engine.drive(Vec2::new(across, along));
            self.engine.face(self.steering().then_some(self.camera.yaw));
            let ahead = Vec3::Y.cross(self.camera.right());
            let way = self.camera.right() * movement.x + ahead * movement.z;
            self.engine
                .control(way, self.keys.contains(&KeyCode::Space));
        }
        self.engine.step(f64::from(seconds));
        self.first_person = !self.flying && self.follow() < FIRST_PERSON;
        self.engine.set_camera(&self.camera);
        self.point();
        self.first_person
    }

    fn press(&mut self, key: KeyCode, repeat: bool) {
        const NUMBERS: [KeyCode; 10] = [
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
            KeyCode::Digit0,
        ];
        self.keys.insert(key);
        if repeat {
            return;
        }
        if key == KeyCode::KeyF && self.engine.player_health().is_some() {
            self.flying = !self.flying;
        }
        if matches!(key, KeyCode::ShiftLeft | KeyCode::ShiftRight) && !self.flying {
            self.locked = !self.locked;
        }
        if key == KeyCode::Backspace {
            self.engine.drop_held();
        }
        if let Some(slot) = NUMBERS.iter().position(|&n| n == key) {
            self.engine.select(slot);
        }
    }

    /// A key pressed while writing a message.
    fn type_key(&mut self, key: KeyCode, text: Option<&str>) {
        match key {
            KeyCode::Enter | KeyCode::NumpadEnter => self.engine.finish_typing(true),
            KeyCode::Escape => self.engine.finish_typing(false),
            KeyCode::Backspace => self.engine.erase(),
            _ => self.engine.type_text(text.unwrap_or_default()),
        }
    }

    /// Moves the camera behind the player. Returns how far behind.
    fn follow(&mut self) -> f32 {
        // With no head to look at, stay put.
        let Some((head, _)) = self.engine.player_head() else {
            return self.zoom.max(FIRST_PERSON);
        };
        let back = -self.camera.forward();
        // With the mouse locked, look past the player's shoulder, so they and
        // what they hold don't block the aim.
        let head = if self.locked && self.zoom > FIRST_PERSON {
            let right = self.camera.right();
            let room = self.engine.room_behind(head, right, SHOULDER + 0.5) - 0.5;
            head + right * room.max(0.0)
        } else {
            head
        };
        // Stop a little short of walls, so they don't get cut open.
        let room = self.engine.room_behind(head, back, self.zoom + 0.5) - 0.5;
        let distance = room.max(ZOOM.0);
        self.camera.position = head + back * distance;
        distance
    }

    /// Shows the player's health in the title bar.
    fn show_health(&mut self) {
        let health = self.engine.player_health();
        let health = health.map(|(now, most)| (now.ceil() as i32, most.ceil() as i32));
        if health != self.health
            && let Some(view) = &self.view
        {
            self.health = health;
            view.window.set_title(&match health {
                Some((now, most)) if now > 0 => format!("Brickwright - health {now}/{most}"),
                Some(_) => "Brickwright - you died, coming back soon".into(),
                None => "Brickwright".into(),
            });
        }
    }

    fn redraw(&self) {
        if let Some(view) = &self.view {
            view.window.request_redraw();
        }
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let movement = self.movement();
        let active = movement != Vec3::ZERO || self.engine.is_busy();
        let now = Instant::now();
        if active && let Some(last) = self.last_frame {
            let seconds = (now - last).as_secs_f32().min(0.1);
            let first_person = self.advance(seconds, movement);
            self.show_health();
            let looks = self.engine.looks(first_person);
            let hud = self.engine.hud(self.screen());
            if let Some(view) = &mut self.view {
                view.renderer.daylight = self.engine.daylight();
                view.renderer.set_parts(&looks, self.camera.position);
                view.renderer.set_hud(&hud);
            }
        }
        self.update_mouse();
        self.last_frame = active.then_some(now);
        if let Some(view) = &self.view
            && let Err(e) = view.draw(&self.camera)
        {
            return self.fail(event_loop, e);
        }
        // Only draw continuously while something is changing.
        if active {
            self.redraw();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        match View::open(event_loop, &self.engine.looks(false), self.camera.position) {
            Ok(view) => {
                self.view = Some(view);
                self.redraw();
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(view) = &mut self.view {
                    view.resize(size.width, size.height);
                }
            }
            WindowEvent::Occluded(false) => self.redraw(),
            WindowEvent::Focused(false) => {
                self.keys.clear();
                self.looking = false;
                self.focused = false;
                self.update_mouse();
            }
            WindowEvent::Focused(true) => {
                self.focused = true;
                self.redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                let down = event.state == ElementState::Pressed;
                if down && self.engine.is_typing() {
                    self.type_key(key, event.text.as_deref());
                    return self.redraw();
                }
                if down && key == KeyCode::Slash && self.engine.player_health().is_some() {
                    self.keys.clear();
                    self.engine.type_text("");
                    return self.redraw();
                }
                if down && key == KeyCode::Escape {
                    return event_loop.exit();
                }
                if down {
                    self.press(key, event.repeat);
                } else {
                    self.keys.remove(&key);
                }
                let typed = match &event.logical_key {
                    Key::Character(text) => text.to_lowercase(),
                    Key::Named(NamedKey::Space) => " ".into(),
                    _ => String::new(),
                };
                if !typed.is_empty() && !event.repeat {
                    self.engine.key(&typed, down);
                }
                self.redraw();
            }
            WindowEvent::CursorMoved { position, .. } if !self.captured => {
                self.cursor = Vec2::new(position.x as f32, position.y as f32);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                // The mouse may have moved since the last frame.
                self.point();
                self.engine
                    .click(state == ElementState::Pressed, self.screen());
                self.redraw();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                self.looking = state == ElementState::Pressed;
                self.update_mouse();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                // Growing from a little above zero makes it easy to leave
                // first person.
                let zoom = self.zoom * ZOOM_STEP.powf(notches);
                self.zoom = zoom.clamp(ZOOM.0, ZOOM.1);
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.captured
        {
            self.camera.look(dx as f32, dy as f32);
            self.redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything but the window itself: keys through to the character.
    #[test]
    fn keys_move_the_player() {
        let engine = Engine::new().unwrap();
        let world = "local p = Instance.new('Part', workspace) p.Anchored = true
            p.Size = Vector3.new(200, 2, 200) p.Position = Vector3.new(0, -1, 0)
            Instance.new('Tool', game.StarterPack).RequiresHandle = false";
        engine.run("test", world).unwrap();
        engine.join();
        let mut app = App::new(engine);
        let play = |app: &mut App, frames: u32| {
            for _ in 0..frames {
                let movement = app.movement();
                app.advance(1.0 / 60.0, movement);
            }
            app.engine.player_head().unwrap().0
        };
        let start = play(&mut app, 20);
        app.press(KeyCode::Space, false);
        assert!(play(&mut app, 15).y > start.y + 4.0, "Space jumps");
        app.keys.clear();
        let landed = play(&mut app, 60);
        assert!((landed.y - start.y).abs() < 0.1);
        app.press(KeyCode::KeyW, false);
        // Jumping works while walking, too.
        app.press(KeyCode::Space, false);
        let away = play(&mut app, 15);
        assert!(away.z < landed.z - 3.0 && away.y > start.y + 4.0, "{away}");
        assert!((app.camera.position - away).length() > 10.0);
        app.keys.clear();
        // Writing a message.
        app.engine.type_text("");
        for letter in ["h", "i", "!"] {
            app.type_key(KeyCode::KeyA, Some(letter));
        }
        app.type_key(KeyCode::Backspace, Some("\u{8}"));
        let listen = "game.Players.LocalPlayer.Chatted:connect(function(m) said = m end)";
        app.engine.run("test", listen).unwrap();
        app.type_key(KeyCode::Enter, Some("\r"));
        assert!(!app.engine.is_typing());
        app.engine.run("test", "assert(said == 'hi')").unwrap();
        app.keys.clear();
        // Locking the mouse turns the character and aims past it.
        app.press(KeyCode::ShiftLeft, false);
        app.keys.clear();
        app.camera.yaw = 1.0;
        play(&mut app, 5);
        let facing = app.engine.player_head().unwrap().1;
        assert!((facing - 1.0).abs() < 0.01, "{facing}");
        assert_eq!(app.aim(), app.screen() / 2.0);
        app.update_mouse();
        assert!(app.captured);
        app.press(KeyCode::ShiftLeft, false);
        app.zoom = ZOOM.0;
        play(&mut app, 2);
        assert!(app.steering(), "first person aims in the middle, too");
        app.zoom = 14.0;
        app.press(KeyCode::ArrowLeft, false);
        let before = app.camera.yaw;
        play(&mut app, 30);
        assert!((app.camera.yaw - before - 1.0).abs() < 0.05 && !app.steering());
        app.press(KeyCode::Digit1, false);
        let holding = "assert(game.Players.LocalPlayer.Character:findFirstChild('Tool'))";
        app.engine.run("test", holding).unwrap();
    }
}

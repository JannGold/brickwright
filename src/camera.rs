//! A free-flying camera.

use glam::{Mat4, Vec2, Vec3};

use crate::cframe::CFrame;
use crate::tree::Part;

const FOV_Y: f32 = 70.0;
const MAX_PITCH: f32 = 1.55;
const LOOK_SPEED: f32 = 0.004;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    /// Radians. Zero looks along -Z, positive turns left.
    pub yaw: f32,
    pub pitch: f32,
}

impl Camera {
    /// Places the camera so that every part is in view.
    pub fn framing(parts: &[Part]) -> Self {
        let low = parts
            .iter()
            .map(|p| p.position - p.size / 2.0)
            .reduce(Vec3::min);
        let high = parts
            .iter()
            .map(|p| p.position + p.size / 2.0)
            .reduce(Vec3::max);
        let (low, high) = (low.unwrap_or(Vec3::ZERO), high.unwrap_or(Vec3::ZERO));
        let radius = ((high - low).length() / 2.0).max(5.0);
        let distance = radius / (FOV_Y.to_radians() / 2.0).sin();
        let back = Vec3::new(0.6, 0.55, 1.0).normalize();
        Camera {
            position: (low + high) / 2.0 + back * distance,
            yaw: back.x.atan2(back.z),
            pitch: -back.y.asin(),
        }
    }

    /// Looks the same way as a `CFrame`, but always level.
    pub fn from_cframe(cframe: &CFrame) -> Option<Self> {
        let forward = (-cframe.rotation.z_axis).try_normalize()?;
        cframe.position.is_finite().then(|| Camera {
            position: cframe.position,
            yaw: (-forward.x).atan2(-forward.z),
            pitch: forward.y.asin().clamp(-MAX_PITCH, MAX_PITCH),
        })
    }

    /// Whether the middle of any part is in view and not too far away.
    pub fn sees_any(&self, parts: &[Part]) -> bool {
        let matrix = self.matrix(1.5);
        parts.iter().any(|p| {
            let clip = matrix * p.position.extend(1.0);
            clip.x.abs() < clip.w && clip.y.abs() < clip.w && clip.w < 500.0
        })
    }

    pub fn forward(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        Vec3::new(-sin_yaw * cos_pitch, sin_pitch, -cos_yaw * cos_pitch)
    }

    /// Which way a spot on the screen looks. Both are in pixels.
    pub fn ray(&self, spot: Vec2, screen: Vec2) -> Vec3 {
        let tall = (FOV_Y.to_radians() / 2.0).tan();
        let across = (spot / screen * 2.0 - 1.0) * Vec2::new(tall * screen.x / screen.y, -tall);
        let up = self.right().cross(self.forward());
        (self.forward() + self.right() * across.x + up * across.y).normalize()
    }

    pub fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin())
    }

    /// Turns by a mouse movement in pixels.
    pub fn look(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw - dx * LOOK_SPEED) % std::f32::consts::TAU;
        self.pitch = (self.pitch - dy * LOOK_SPEED).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// `input` is right, up and forward, each from -1 to 1.
    pub fn fly(&mut self, input: Vec3, distance: f32) {
        let direction = self.right() * input.x + Vec3::Y * input.y + self.forward() * input.z;
        self.position += direction.normalize_or_zero() * distance;
    }

    /// World space to clip space, with depth from 0 to 1. Depth is reversed
    /// (1 is near) to keep precision in big worlds.
    pub fn matrix(&self, aspect: f32) -> Mat4 {
        let f = 1.0 / (FOV_Y.to_radians() / 2.0).tan();
        let near = 0.1;
        let projection = Mat4::from_cols_array(&[
            f / aspect,
            0.0,
            0.0,
            0.0, //
            0.0,
            f,
            0.0,
            0.0, //
            0.0,
            0.0,
            0.0,
            -1.0, //
            0.0,
            0.0,
            near,
            0.0,
        ]);
        let (r, d) = (self.right(), self.forward());
        let u = r.cross(d);
        let p = self.position;
        let view = Mat4::from_cols_array(&[
            r.x,
            u.x,
            -d.x,
            0.0, //
            r.y,
            u.y,
            -d.y,
            0.0, //
            r.z,
            u.z,
            -d.z,
            0.0, //
            -r.dot(p),
            -u.dot(p),
            d.dot(p),
            1.0,
        ]);
        projection * view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn directions() {
        let mut c = Camera {
            position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
        };
        assert!(close(c.forward(), -Vec3::Z) && close(c.right(), Vec3::X));
        c.fly(Vec3::new(0.0, 0.0, 1.0), 3.0);
        assert!(close(c.position, Vec3::new(0.0, 0.0, -3.0)));
        c.look(100.0, 0.0);
        assert!(
            c.forward().x > 0.0,
            "moving the mouse right should look right"
        );
        c.look(0.0, -1e6);
        assert_eq!(c.pitch, MAX_PITCH);
    }

    #[test]
    fn rays_go_through_what_is_drawn_there() {
        let c = Camera {
            position: Vec3::new(3.0, 5.0, 7.0),
            yaw: 0.7,
            pitch: -0.4,
        };
        let screen = Vec2::new(1280.0, 720.0);
        assert!(close(c.ray(screen / 2.0, screen), c.forward()));
        let spot = Vec2::new(200.0, 650.0);
        let clip =
            c.matrix(screen.x / screen.y) * (c.position + c.ray(spot, screen) * 9.0).extend(1.0);
        let drawn = (Vec2::new(clip.x, -clip.y) / clip.w + 1.0) / 2.0 * screen;
        assert!((drawn - spot).length() < 0.1, "{drawn}");
    }

    #[test]
    fn framing_shows_every_corner() {
        let part = |position, size| Part {
            position,
            size,
            ..Default::default()
        };
        let parts = [
            part(Vec3::ZERO, Vec3::new(100.0, 1.0, 60.0)),
            part(Vec3::new(5.0, 30.0, 0.0), Vec3::splat(4.0)),
        ];
        let m = Camera::framing(&parts).matrix(16.0 / 9.0);
        for p in &parts {
            for i in 0..8 {
                let sign = |bit: i32| if i & bit == 0 { -0.5 } else { 0.5 };
                let corner = p.position + p.size * Vec3::new(sign(1), sign(2), sign(4));
                let clip = m * corner.extend(1.0);
                assert!(clip.w > 0.0 && clip.x.abs() <= clip.w && clip.y.abs() <= clip.w);
                assert!(clip.z > 0.0 && clip.z <= clip.w);
            }
        }
    }
}

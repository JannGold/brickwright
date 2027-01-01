//! `CFrame`: a position and a rotation together.

use glam::{Mat3, Quat, Vec3};
use mlua::{
    Error, FromLua, FromLuaMulti, IntoLua, Lua, MetaMethod, MultiValue, Result, UserData,
    UserDataFields, UserDataMethods, Value, Variadic,
};
use rbx_dom_weak::types;

use crate::values::{Vector3, from_lua};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CFrame {
    pub position: Vec3,
    /// Columns are the right, up and back directions.
    pub rotation: Mat3,
}
from_lua!(CFrame);

impl From<types::CFrame> for CFrame {
    fn from(c: types::CFrame) -> Self {
        let vec = |v: types::Vector3| Vec3::new(v.x, v.y, v.z);
        let r = c.orientation;
        CFrame {
            position: vec(c.position),
            // The file lists the matrix one row at a time.
            rotation: Mat3::from_cols(vec(r.x), vec(r.y), vec(r.z)).transpose(),
        }
    }
}

impl From<CFrame> for types::CFrame {
    fn from(c: CFrame) -> Self {
        let vec = |v: Vec3| types::Vector3::new(v.x, v.y, v.z);
        let r = c.rotation.transpose();
        let rows = types::Matrix3::new(vec(r.x_axis), vec(r.y_axis), vec(r.z_axis));
        types::CFrame::new(vec(c.position), rows)
    }
}

impl CFrame {
    pub fn from_parts(position: Vec3, rotation: Quat) -> Self {
        CFrame {
            position,
            rotation: Mat3::from_quat(rotation),
        }
    }

    fn at(position: Vec3) -> Self {
        CFrame {
            position,
            rotation: Mat3::IDENTITY,
        }
    }

    /// At `position`, with its front (-Z) facing `target`.
    fn looking_at(position: Vec3, target: Vec3) -> Self {
        let Some(back) = (position - target).try_normalize() else {
            return CFrame::at(position);
        };
        // Straight up or down leaves "right" undefined, so pick one.
        let right = Vec3::Y.cross(back).try_normalize().unwrap_or(Vec3::X);
        CFrame {
            position,
            rotation: Mat3::from_cols(right, back.cross(right), back),
        }
    }

    /// The rotation as a clean quaternion, or `None` if it isn't a rotation
    /// at all, such as all zeros or a mirror image.
    pub fn quat(&self) -> Option<Quat> {
        let x = self.rotation.x_axis.try_normalize()?;
        let y = (self.rotation.y_axis - x * x.dot(self.rotation.y_axis)).try_normalize()?;
        let z = x.cross(y);
        (z.dot(self.rotation.z_axis) > 0.0)
            .then(|| Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize())
    }

    fn inverse(&self) -> Self {
        let rotation = self.rotation.transpose();
        CFrame {
            position: -(rotation * self.position),
            rotation,
        }
    }

    fn point(&self, p: Vec3) -> Vec3 {
        self.rotation * p + self.position
    }

    fn then(&self, next: &CFrame) -> Self {
        CFrame {
            position: self.point(next.position),
            rotation: self.rotation * next.rotation,
        }
    }

    fn lerp(&self, goal: &CFrame, t: f32) -> Self {
        let position = self.position + (goal.position - self.position) * t;
        match (self.quat(), goal.quat()) {
            (Some(a), Some(b)) => CFrame::from_parts(position, a.slerp(b, t)),
            _ => CFrame {
                position,
                rotation: self.rotation,
            },
        }
    }

    /// Position, then the rotation matrix one row at a time.
    fn components(&self) -> [f32; 12] {
        let (p, r) = (self.position, self.rotation.transpose().to_cols_array());
        [
            p.x, p.y, p.z, r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8],
        ]
    }

    fn from_numbers(n: &[f32]) -> Option<Self> {
        let position = Vec3::new(*n.first()?, *n.get(1)?, *n.get(2)?);
        let rotation = match n.len() {
            3 => Mat3::IDENTITY,
            7 => {
                let q = Quat::from_xyzw(n[3], n[4], n[5], n[6]);
                Mat3::from_quat((q.length_squared() > 0.0).then(|| q.normalize())?)
            }
            12 => Mat3::from_cols_slice(&n[3..]).transpose(),
            _ => return None,
        };
        Some(CFrame { position, rotation })
    }
}

/// Turns about Z, then Y, then X. Angles are in radians.
pub fn rotation_xyz(angles: Vec3) -> Mat3 {
    Mat3::from_rotation_x(angles.x)
        * Mat3::from_rotation_y(angles.y)
        * Mat3::from_rotation_z(angles.z)
}

/// The angles that `rotation_xyz` would need to give this rotation.
pub fn angles_xyz(r: &Mat3) -> Vec3 {
    let sin_y = r.z_axis.x;
    // Unlike asin, this stays accurate near a quarter turn.
    let y = sin_y.atan2(r.x_axis.x.hypot(r.y_axis.x));
    if sin_y.abs() > 0.999_999 {
        // Pointing straight along X, where X and Z turns are the same thing.
        return Vec3::new(r.y_axis.z.atan2(r.y_axis.y), y, 0.0);
    }
    Vec3::new(
        (-r.z_axis.y).atan2(r.z_axis.z),
        y,
        (-r.y_axis.x).atan2(r.x_axis.x),
    )
}

fn new(lua: &Lua, args: MultiValue) -> Result<CFrame> {
    match args.front() {
        None => Ok(CFrame::at(Vec3::ZERO)),
        Some(Value::UserData(_)) => {
            let (position, target): (Vector3, Option<Vector3>) =
                FromLuaMulti::from_lua_multi(args, lua)?;
            Ok(match target {
                Some(target) => CFrame::looking_at(position.0, target.0),
                None => CFrame::at(position.0),
            })
        }
        Some(_) => {
            let numbers: Variadic<f32> = FromLuaMulti::from_lua_multi(args, lua)?;
            CFrame::from_numbers(&numbers).ok_or_else(|| {
                Error::runtime("CFrame.new takes 0, 3, 7 or 12 numbers, or one or two Vector3s")
            })
        }
    }
}

impl UserData for CFrame {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        for name in ["p", "Position"] {
            fields.add_field_method_get(name, |_, c| Ok(Vector3(c.position)));
        }
        for (upper, lower, axis) in [("X", "x", 0), ("Y", "y", 1), ("Z", "z", 2)] {
            fields.add_field_method_get(upper, move |_, c| Ok(c.position[axis]));
            fields.add_field_method_get(lower, move |_, c| Ok(c.position[axis]));
        }
        for name in ["lookVector", "LookVector"] {
            fields.add_field_method_get(name, |_, c| Ok(Vector3(-c.rotation.z_axis)));
        }
        for name in ["rightVector", "RightVector"] {
            fields.add_field_method_get(name, |_, c| Ok(Vector3(c.rotation.x_axis)));
        }
        for name in ["upVector", "UpVector"] {
            fields.add_field_method_get(name, |_, c| Ok(Vector3(c.rotation.y_axis)));
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        for name in ["inverse", "Inverse"] {
            methods.add_method(name, |_, c, ()| Ok(c.inverse()));
        }
        for name in ["lerp", "Lerp"] {
            methods.add_method(name, |_, c, (goal, t): (CFrame, f32)| Ok(c.lerp(&goal, t)));
        }
        for name in ["toWorldSpace", "ToWorldSpace"] {
            methods.add_method(name, |_, c, other: CFrame| Ok(c.then(&other)));
        }
        for name in ["toObjectSpace", "ToObjectSpace"] {
            methods.add_method(name, |_, c, other: CFrame| Ok(c.inverse().then(&other)));
        }
        for name in ["pointToWorldSpace", "PointToWorldSpace"] {
            methods.add_method(name, |_, c, p: Vector3| Ok(Vector3(c.point(p.0))));
        }
        for name in ["pointToObjectSpace", "PointToObjectSpace"] {
            methods.add_method(name, |_, c, p: Vector3| Ok(Vector3(c.inverse().point(p.0))));
        }
        for name in ["vectorToWorldSpace", "VectorToWorldSpace"] {
            methods.add_method(name, |_, c, v: Vector3| Ok(Vector3(c.rotation * v.0)));
        }
        for name in ["vectorToObjectSpace", "VectorToObjectSpace"] {
            methods.add_method(name, |_, c, v: Vector3| {
                Ok(Vector3(c.rotation.transpose() * v.0))
            });
        }
        for name in ["components", "GetComponents"] {
            methods.add_method(name, |_, c, ()| Ok(Variadic::from_iter(c.components())));
        }
        for name in ["toEulerAnglesXYZ", "ToEulerAnglesXYZ"] {
            methods.add_method(name, |_, c, ()| {
                let a = angles_xyz(&c.rotation);
                Ok((a.x, a.y, a.z))
            });
        }

        methods.add_meta_function(MetaMethod::Mul, |lua, (a, b): (CFrame, Value)| {
            if let Ok(other) = CFrame::from_lua(b.clone(), lua) {
                return a.then(&other).into_lua(lua);
            }
            match Vector3::from_lua(b, lua) {
                Ok(p) => Vector3(a.point(p.0)).into_lua(lua),
                Err(_) => Err(Error::runtime(
                    "a CFrame can only be multiplied by a CFrame or a Vector3",
                )),
            }
        });
        methods.add_meta_function(MetaMethod::Add, |_, (c, v): (CFrame, Vector3)| {
            Ok(CFrame {
                position: c.position + v.0,
                ..c
            })
        });
        methods.add_meta_function(MetaMethod::Sub, |_, (c, v): (CFrame, Vector3)| {
            Ok(CFrame {
                position: c.position - v.0,
                ..c
            })
        });
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (CFrame, CFrame)| Ok(a == b));
        methods.add_meta_method(MetaMethod::ToString, |_, c, ()| {
            Ok(c.components().map(|n| n.to_string()).join(", "))
        });
    }
}

pub fn install(lua: &Lua) -> Result<()> {
    let table = lua.create_table()?;
    table.set("new", lua.create_function(new)?)?;
    for name in ["Angles", "fromEulerAnglesXYZ"] {
        table.set(
            name,
            lua.create_function(|_, (x, y, z): (f32, f32, f32)| {
                Ok(CFrame {
                    position: Vec3::ZERO,
                    rotation: rotation_xyz(Vec3::new(x, y, z)),
                })
            })?,
        )?;
    }
    table.set(
        "fromAxisAngle",
        lua.create_function(|_, (axis, angle): (Vector3, f32)| {
            let axis = axis.0.try_normalize();
            let axis = axis.ok_or_else(|| Error::runtime("the axis can't be zero"))?;
            Ok(CFrame {
                position: Vec3::ZERO,
                rotation: Mat3::from_axis_angle(axis, angle),
            })
        })?,
    )?;
    lua.globals().set("CFrame", table)
}

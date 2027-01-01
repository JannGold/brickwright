//! Value types scripts use: `Vector3` and `Color3`.

use glam::{Vec2, Vec3};
use mlua::{FromLua, Lua, MetaMethod, Result, UserData, UserDataFields, UserDataMethods, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vector3(pub Vec3);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vector2(pub Vec2);

/// Red, green and blue from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color3(pub Vec3);

/// A length on the screen: a share of whatever contains it, plus pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UDim(pub f32, pub i32);

/// A width and height, or a position, on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UDim2(pub [UDim; 2]);

macro_rules! from_lua {
    ($type:ident) => {
        impl mlua::FromLua for $type {
            fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
                if let mlua::Value::UserData(data) = &value
                    && let Ok(v) = data.borrow::<$type>()
                {
                    return Ok(*v);
                }
                Err(mlua::Error::runtime(format!(
                    concat!("expected a ", stringify!($type), ", got {}"),
                    value.type_name()
                )))
            }
        }
    };
}
pub(crate) use from_lua;
from_lua!(UDim);
from_lua!(UDim2);
from_lua!(Vector3);
from_lua!(Vector2);
from_lua!(Color3);

/// A scale factor: a number, or a Vector3 for each axis.
fn factor(value: Value, lua: &Lua) -> Result<Vec3> {
    match value {
        Value::Integer(n) => Ok(Vec3::splat(n as f32)),
        Value::Number(n) => Ok(Vec3::splat(n as f32)),
        other => Ok(Vector3::from_lua(other, lua)?.0),
    }
}

impl UserData for Vector3 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        for (upper, lower, axis) in [("X", "x", 0), ("Y", "y", 1), ("Z", "z", 2)] {
            fields.add_field_method_get(upper, move |_, v| Ok(v.0[axis]));
            fields.add_field_method_get(lower, move |_, v| Ok(v.0[axis]));
        }
        for name in ["Magnitude", "magnitude"] {
            fields.add_field_method_get(name, |_, v| Ok(v.0.length()));
        }
        for name in ["Unit", "unit"] {
            fields.add_field_method_get(name, |_, v| Ok(Vector3(v.0.normalize_or_zero())));
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Dot", |_, a, b: Vector3| Ok(a.0.dot(b.0)));
        methods.add_method("Cross", |_, a, b: Vector3| Ok(Vector3(a.0.cross(b.0))));
        methods.add_method("Lerp", |_, a, (b, t): (Vector3, f32)| {
            Ok(Vector3(a.0 + (b.0 - a.0) * t))
        });
        methods.add_meta_function(MetaMethod::Add, |_, (a, b): (Vector3, Vector3)| {
            Ok(Vector3(a.0 + b.0))
        });
        methods.add_meta_function(MetaMethod::Sub, |_, (a, b): (Vector3, Vector3)| {
            Ok(Vector3(a.0 - b.0))
        });
        methods.add_meta_function(MetaMethod::Mul, |lua, (a, b): (Value, Value)| {
            Ok(Vector3(factor(a, lua)? * factor(b, lua)?))
        });
        methods.add_meta_function(MetaMethod::Div, |lua, (a, b): (Value, Value)| {
            Ok(Vector3(factor(a, lua)? / factor(b, lua)?))
        });
        methods.add_meta_method(MetaMethod::Unm, |_, v, ()| Ok(Vector3(-v.0)));
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (Vector3, Vector3)| Ok(a == b));
        methods.add_meta_method(MetaMethod::ToString, |_, v, ()| {
            Ok(format!("{}, {}, {}", v.0.x, v.0.y, v.0.z))
        });
    }
}

/// Like `factor`, for two axes.
fn factor2(value: Value, lua: &Lua) -> Result<Vec2> {
    match value {
        Value::Integer(n) => Ok(Vec2::splat(n as f32)),
        Value::Number(n) => Ok(Vec2::splat(n as f32)),
        other => Ok(Vector2::from_lua(other, lua)?.0),
    }
}

impl UserData for Vector2 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        for (upper, lower, axis) in [("X", "x", 0), ("Y", "y", 1)] {
            fields.add_field_method_get(upper, move |_, v| Ok(v.0[axis]));
            fields.add_field_method_get(lower, move |_, v| Ok(v.0[axis]));
        }
        for name in ["Magnitude", "magnitude"] {
            fields.add_field_method_get(name, |_, v| Ok(v.0.length()));
        }
        for name in ["Unit", "unit"] {
            fields.add_field_method_get(name, |_, v| Ok(Vector2(v.0.normalize_or_zero())));
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_function(MetaMethod::Add, |_, (a, b): (Vector2, Vector2)| {
            Ok(Vector2(a.0 + b.0))
        });
        methods.add_meta_function(MetaMethod::Sub, |_, (a, b): (Vector2, Vector2)| {
            Ok(Vector2(a.0 - b.0))
        });
        methods.add_meta_function(MetaMethod::Mul, |lua, (a, b): (Value, Value)| {
            Ok(Vector2(factor2(a, lua)? * factor2(b, lua)?))
        });
        methods.add_meta_function(MetaMethod::Div, |lua, (a, b): (Value, Value)| {
            Ok(Vector2(factor2(a, lua)? / factor2(b, lua)?))
        });
        methods.add_meta_method(MetaMethod::Unm, |_, v, ()| Ok(Vector2(-v.0)));
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (Vector2, Vector2)| Ok(a == b));
        methods.add_meta_method(MetaMethod::ToString, |_, v, ()| {
            Ok(format!("{}, {}", v.0.x, v.0.y))
        });
    }
}

impl UserData for UDim {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Scale", |_, d| Ok(d.0));
        fields.add_field_method_get("Offset", |_, d| Ok(d.1));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (UDim, UDim)| Ok(a == b));
        methods.add_meta_method(MetaMethod::ToString, |_, d, ()| {
            Ok(format!("{}, {}", d.0, d.1))
        });
    }
}

impl UserData for UDim2 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("X", |_, d| Ok(d.0[0]));
        fields.add_field_method_get("Y", |_, d| Ok(d.0[1]));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let combine = |a: UDim2, b: UDim2, sign: i32| {
            let add = |i: usize| {
                let (a, b) = (a.0[i], b.0[i]);
                UDim(
                    a.0 + b.0 * sign as f32,
                    a.1.saturating_add(b.1.saturating_mul(sign)),
                )
            };
            UDim2([add(0), add(1)])
        };
        methods.add_meta_function(MetaMethod::Add, move |_, (a, b)| Ok(combine(a, b, 1)));
        methods.add_meta_function(MetaMethod::Sub, move |_, (a, b)| Ok(combine(a, b, -1)));
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (UDim2, UDim2)| Ok(a == b));
        methods.add_meta_method(MetaMethod::ToString, |_, d, ()| {
            let [x, y] = d.0;
            Ok(format!("{{{}, {}}}, {{{}, {}}}", x.0, x.1, y.0, y.1))
        });
    }
}

impl UserData for Color3 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        for (upper, lower, channel) in [("R", "r", 0), ("G", "g", 1), ("B", "b", 2)] {
            fields.add_field_method_get(upper, move |_, c| Ok(c.0[channel]));
            fields.add_field_method_get(lower, move |_, c| Ok(c.0[channel]));
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (Color3, Color3)| Ok(a == b));
        methods.add_meta_method(MetaMethod::ToString, |_, c, ()| {
            Ok(format!("{}, {}, {}", c.0.x, c.0.y, c.0.z))
        });
    }
}

type Triple = (Option<f32>, Option<f32>, Option<f32>);

fn triple((x, y, z): Triple) -> Vec3 {
    Vec3::new(x.unwrap_or(0.0), y.unwrap_or(0.0), z.unwrap_or(0.0))
}

pub fn install(lua: &Lua) -> Result<()> {
    let vector = lua.create_table()?;
    vector.set(
        "new",
        lua.create_function(|_, xyz: Triple| Ok(Vector3(triple(xyz))))?,
    )?;
    lua.globals().set("Vector3", vector)?;

    let vector = lua.create_table()?;
    vector.set(
        "new",
        lua.create_function(|_, (x, y): (Option<f32>, Option<f32>)| {
            Ok(Vector2(Vec2::new(x.unwrap_or(0.0), y.unwrap_or(0.0))))
        })?,
    )?;
    lua.globals().set("Vector2", vector)?;

    type Lengths = (Option<f32>, Option<f64>, Option<f32>, Option<f64>);
    let udim = |scale: Option<f32>, offset: Option<f64>| {
        UDim(scale.unwrap_or(0.0), offset.unwrap_or(0.0) as i32)
    };
    let table = lua.create_table()?;
    table.set("new", lua.create_function(move |_, (s, o)| Ok(udim(s, o)))?)?;
    lua.globals().set("UDim", table)?;
    let table = lua.create_table()?;
    table.set(
        "new",
        lua.create_function(move |_, (a, b, c, d): Lengths| Ok(UDim2([udim(a, b), udim(c, d)])))?,
    )?;
    lua.globals().set("UDim2", table)?;

    let color = lua.create_table()?;
    color.set(
        "new",
        lua.create_function(|_, rgb: Triple| Ok(Color3(triple(rgb))))?,
    )?;
    color.set(
        "fromRGB",
        lua.create_function(|_, rgb: Triple| Ok(Color3(triple(rgb) / 255.0)))?,
    )?;
    lua.globals().set("Color3", color)
}

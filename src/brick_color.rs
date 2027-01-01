//! `BrickColor`: the named palette. The table comes from `rbx_types`.

use std::sync::LazyLock;

use glam::Vec3;
use mlua::{
    Error, FromLua, FromLuaMulti, Function, Lua, MetaMethod, MultiValue, Result, UserData,
    UserDataFields, UserDataMethods, Value,
};
use rbx_types::BrickColor as Named;

use crate::values::{Color3, from_lua};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrickColor(Named);
from_lua!(BrickColor);

/// Used for new parts, and for names and numbers that don't exist.
impl Default for BrickColor {
    fn default() -> Self {
        BrickColor(Named::MediumStoneGrey)
    }
}

static PALETTE: LazyLock<Vec<BrickColor>> = LazyLock::new(|| {
    (0..2000)
        .filter_map(Named::from_number)
        .map(BrickColor)
        .collect()
});

impl BrickColor {
    pub fn nearest(color: Vec3) -> Self {
        let distance = |c: &BrickColor| c.color().distance_squared(color);
        let best = PALETTE
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        best.copied().unwrap_or_default()
    }

    /// Red, green and blue from 0 to 1.
    pub fn color(&self) -> Vec3 {
        let c = self.0.to_color3uint8();
        Vec3::new(c.r.into(), c.g.into(), c.b.into()) / 255.0
    }

    pub fn named(self) -> Named {
        self.0
    }

    pub fn from_number(number: i64) -> Self {
        let named = u16::try_from(number).ok().and_then(Named::from_number);
        named.map(BrickColor).unwrap_or_default()
    }

    fn from_name(name: &str) -> Self {
        Named::from_name(name).map(BrickColor).unwrap_or_default()
    }
}

impl From<Named> for BrickColor {
    fn from(named: Named) -> Self {
        BrickColor(named)
    }
}

impl UserData for BrickColor {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Name", |_, c| Ok(c.0.to_string()));
        fields.add_field_method_get("Number", |_, c| Ok(c.0 as u16));
        fields.add_field_method_get("Color", |_, c| Ok(Color3(c.color())));
        for (name, channel) in [("r", 0), ("g", 1), ("b", 2)] {
            fields.add_field_method_get(name, move |_, c| Ok(c.color()[channel]));
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (BrickColor, BrickColor)| {
            Ok(a == b)
        });
        methods.add_meta_method(MetaMethod::ToString, |_, c, ()| Ok(c.0.to_string()));
    }
}

fn new(lua: &Lua, args: MultiValue) -> Result<BrickColor> {
    if args.len() >= 3 {
        let (r, g, b) = FromLuaMulti::from_lua_multi(args, lua)?;
        return Ok(BrickColor::nearest(Vec3::new(r, g, b)));
    }
    match args.into_iter().next() {
        Some(Value::String(name)) => Ok(BrickColor::from_name(&name.to_str()?)),
        Some(Value::Integer(n)) => Ok(BrickColor::from_number(n)),
        Some(value @ Value::UserData(_)) => {
            Ok(BrickColor::nearest(Color3::from_lua(value, lua)?.0))
        }
        _ => Err(Error::runtime(
            "BrickColor.new takes a name, a number, a Color3, or red, green and blue",
        )),
    }
}

pub fn install(lua: &Lua) -> Result<()> {
    let table = lua.create_table()?;
    table.set("new", lua.create_function(new)?)?;
    for (short, name) in [
        ("White", "White"),
        ("Gray", "Medium stone grey"),
        ("DarkGray", "Dark stone grey"),
        ("Black", "Black"),
        ("Red", "Bright red"),
        ("Yellow", "Bright yellow"),
        ("Green", "Dark green"),
        ("Blue", "Bright blue"),
    ] {
        table.set(
            short,
            lua.create_function(move |_, ()| Ok(BrickColor::from_name(name)))?,
        )?;
    }
    // Lua's own generator, so `math.randomseed` applies here too.
    let random: Function = lua.globals().get::<mlua::Table>("math")?.get("random")?;
    let pick = lua.create_function(move |_, ()| {
        let index: usize = random.call(PALETTE.len())?;
        Ok(PALETTE[index - 1])
    })?;
    table.set("random", &pick)?;
    table.set("Random", pick)?;
    lua.globals().set("BrickColor", table)
}

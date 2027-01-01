//! Documented classes, properties and enums, from the open-source
//! `rbx_reflection_database`. Lets scripts use things the engine doesn't act
//! on yet: their values are checked and stored, just without any effect.

use mlua::{Error, FromLua, IntoLua, Lua, MetaMethod, Result, Table, UserData, UserDataFields};
use mlua::{UserDataMethods, Value};
use rbx_dom_weak::types::{self, Variant, VariantType};
use rbx_reflection::{
    ClassDescriptor, ClassTag, DataType, EnumDescriptor, PropertyDescriptor, PropertyKind,
    ReflectionDatabase, Scriptability,
};

use crate::brick_color::BrickColor;
use crate::cframe::CFrame;
use crate::tree::Id;
use crate::values::{Color3, UDim, UDim2, Vector2, Vector3};

type Class = ClassDescriptor<'static>;
type Property = PropertyDescriptor<'static>;

/// A stored property value.
#[derive(Debug, Clone)]
pub enum Prop {
    Value(Variant),
    Instance(Id),
}

fn database() -> &'static ReflectionDatabase<'static> {
    rbx_reflection_database::get_bundled()
}

fn class(name: &str) -> Option<&'static Class> {
    database().classes.get(name)
}

fn lineage(name: &str) -> impl Iterator<Item = &'static Class> {
    std::iter::successors(class(name), |c| c.superclass.and_then(class))
}

pub fn is_a(name: &str, ancestor: &str) -> bool {
    lineage(name).any(|c| c.name == ancestor)
}

/// Whether `Instance.new` should accept this class.
pub fn is_creatable(name: &str) -> bool {
    class(name).is_some_and(|c| {
        !c.tags.contains(&ClassTag::NotCreatable) && !c.tags.contains(&ClassTag::Service)
    })
}

pub fn is_service(name: &str) -> bool {
    class(name).is_some_and(|c| c.tags.contains(&ClassTag::Service))
}

/// The starting value of a number property.
pub fn default_number(name: &str, property: &str) -> Option<f32> {
    as_number(lineage(name).find_map(|c| c.default_properties.get(property))?)
}

pub fn as_number(value: &Variant) -> Option<f32> {
    match *value {
        Variant::Float32(n) => Some(n),
        Variant::Float64(n) => Some(n as f32),
        Variant::Int32(n) => Some(n as f32),
        Variant::Int64(n) => Some(n as f32),
        _ => None,
    }
}

/// Finds a property scripts can use. Old scripts often start names with a
/// lowercase letter, so that's accepted too.
pub fn property(class: &str, name: &str) -> Option<&'static Property> {
    // These were renamed, but are listed as if they had nothing in common.
    let name = match (class, name) {
        ("Sound", "Pitch" | "pitch") => "PlaybackSpeed",
        _ => name,
    };
    let find = |name: &str| {
        let mut found = lineage(class).find_map(|c| c.properties.get(name))?;
        if let PropertyKind::Alias { alias_for } = &found.kind {
            found = lineage(class).find_map(|c| c.properties.get(alias_for))?;
        }
        (!matches!(found.scriptability, Scriptability::None)).then_some(found)
    };
    find(name).or_else(|| {
        let first = name.chars().next().filter(char::is_ascii_lowercase)?;
        find(&format!("{}{}", first.to_ascii_uppercase(), &name[1..]))
    })
}

pub fn is_read_only(property: &Property) -> bool {
    matches!(property.scriptability, Scriptability::Read)
}

/// The value a property has before anything sets it. Nil if it isn't known.
pub fn default(lua: &Lua, class: &str, property: &Property) -> Result<Value> {
    match lineage(class).find_map(|c| c.default_properties.get(property.name)) {
        Some(value) => to_lua(lua, property, value),
        // Read-only counts and flags, like `NumPlayers`, have none listed.
        None => match property.data_type {
            DataType::Value(
                VariantType::Int32
                | VariantType::Int64
                | VariantType::Float32
                | VariantType::Float64,
            ) => 0.into_lua(lua),
            DataType::Value(VariantType::Bool) => false.into_lua(lua),
            _ => Ok(Value::Nil),
        },
    }
}

/// Converts a stored value. Types scripts can't use yet come out as nil.
pub fn to_lua(lua: &Lua, property: &Property, value: &Variant) -> Result<Value> {
    if let (DataType::Enum(name), Variant::Enum(e)) = (&property.data_type, value) {
        return enum_item(lua, name, |_, v| v == e.to_u32());
    }
    match value {
        Variant::Bool(b) => b.into_lua(lua),
        Variant::Int32(n) => n.into_lua(lua),
        Variant::Int64(n) => n.into_lua(lua),
        Variant::Float32(n) => n.into_lua(lua),
        Variant::Float64(n) => n.into_lua(lua),
        Variant::String(s) => s.as_str().into_lua(lua),
        Variant::ContentId(s) => s.as_str().into_lua(lua),
        Variant::BrickColor(c) => BrickColor::from(*c).into_lua(lua),
        Variant::Color3(c) => Color3(glam::Vec3::new(c.r, c.g, c.b)).into_lua(lua),
        Variant::Vector2(v) => Vector2(glam::Vec2::new(v.x, v.y)).into_lua(lua),
        Variant::Vector3(v) => Vector3(glam::Vec3::new(v.x, v.y, v.z)).into_lua(lua),
        Variant::CFrame(c) => CFrame::from(*c).into_lua(lua),
        Variant::UDim2(d) => UDim2([d.x, d.y].map(|d| UDim(d.scale, d.offset))).into_lua(lua),
        _ => Ok(Value::Nil),
    }
}

/// Checks and converts a value a script wants to store.
pub fn from_lua(lua: &Lua, property: &Property, value: Value) -> Result<Variant> {
    let kind = match &property.data_type {
        DataType::Enum(name) => return enum_value(lua, name, value),
        DataType::Value(kind) => *kind,
        _ => return Err(unsupported(property)),
    };
    Ok(match kind {
        VariantType::Bool => match value {
            Value::Boolean(b) => b.into(),
            _ => return Err(wrong_type(property, "true or false", &value)),
        },
        VariantType::Int32 => (f64::from_lua(value, lua)?.round() as i32).into(),
        VariantType::Int64 => (f64::from_lua(value, lua)?.round() as i64).into(),
        VariantType::Float32 => f32::from_lua(value, lua)?.into(),
        VariantType::Float64 => f64::from_lua(value, lua)?.into(),
        VariantType::String => String::from_lua(value, lua)?.into(),
        VariantType::ContentId => {
            Variant::ContentId(types::ContentId::from(String::from_lua(value, lua)?))
        }
        VariantType::BrickColor => Variant::BrickColor(BrickColor::from_lua(value, lua)?.named()),
        VariantType::Color3 => {
            let c = Color3::from_lua(value, lua)?.0;
            types::Color3::new(c.x, c.y, c.z).into()
        }
        VariantType::Vector2 => {
            let v = Vector2::from_lua(value, lua)?.0;
            types::Vector2::new(v.x, v.y).into()
        }
        VariantType::Vector3 => {
            let v = Vector3::from_lua(value, lua)?.0;
            types::Vector3::new(v.x, v.y, v.z).into()
        }
        VariantType::UDim2 => {
            let [x, y] = UDim2::from_lua(value, lua)?
                .0
                .map(|d| types::UDim::new(d.0, d.1));
            types::UDim2::new(x, y).into()
        }
        VariantType::CFrame => Variant::CFrame(CFrame::from_lua(value, lua)?.into()),
        _ => return Err(unsupported(property)),
    })
}

fn unsupported(property: &Property) -> Error {
    Error::runtime(format!("{} can't be set yet", property.name))
}

fn wrong_type(property: &Property, wanted: &str, got: &Value) -> Error {
    let (name, got) = (property.name, got.type_name());
    Error::runtime(format!("{name} must be {wanted}, not a {got}"))
}

/// One choice, such as `Enum.SurfaceType.Smooth`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct EnumItem {
    kind: &'static str,
    name: &'static str,
    value: u32,
}

impl UserData for EnumItem {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Name", |_, item| Ok(item.name));
        fields.add_field_method_get("Value", |_, item| Ok(item.value));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, item, ()| {
            Ok(format!("Enum.{}.{}", item.kind, item.name))
        });
    }
}

/// Finds an item through the `Enum` table, so each one is a single object
/// that compares equal and works as a table key.
fn enum_item(lua: &Lua, kind: &str, wanted: impl Fn(&str, u32) -> bool) -> Result<Value> {
    let Some(kind) = database().enums.get(kind) else {
        return Ok(Value::Nil);
    };
    match kind
        .items
        .iter()
        .find(|&(name, &value)| wanted(name, value))
    {
        Some((name, _)) => {
            let enums: Table = lua.named_registry_value(ENUMS)?;
            enums.get::<Table>(kind.name)?.get(*name)
        }
        None => Ok(Value::Nil),
    }
}

/// Accepts an item, its name or its number.
fn enum_value(lua: &Lua, kind: &str, value: Value) -> Result<Variant> {
    let item = match &value {
        Value::UserData(data) => match data.borrow::<EnumItem>() {
            Ok(item) if item.kind == kind => return Ok(types::Enum::from_u32(item.value).into()),
            _ => Value::Nil,
        },
        Value::String(s) => {
            let s = s.to_str()?;
            enum_item(lua, kind, |name, _| name == &*s)?
        }
        Value::Integer(n) => enum_item(lua, kind, |_, v| i64::from(v) == *n)?,
        _ => Value::Nil,
    };
    match item {
        Value::UserData(item) => Ok(types::Enum::from_u32(item.borrow::<EnumItem>()?.value).into()),
        _ => Err(Error::runtime(format!("expected an Enum.{kind}"))),
    }
}

const ENUMS: &str = "brickwright.enums";

fn enum_table(lua: &Lua, kind: &'static EnumDescriptor<'static>) -> Result<Table> {
    let table = lua.create_table()?;
    for (&name, &value) in &kind.items {
        table.set(
            name,
            EnumItem {
                kind: kind.name,
                name,
                value,
            },
        )?;
    }
    let meta = lua.create_table()?;
    let missing = lua.create_function(move |_, (_, key): (Value, String)| -> Result<()> {
        Err(Error::runtime(format!(
            "{key} is not a valid member of Enum.{}",
            kind.name
        )))
    })?;
    meta.set("__index", missing)?;
    table.set_metatable(Some(meta))?;
    Ok(table)
}

pub fn install(lua: &Lua) -> Result<()> {
    let from_side = lua.create_function(|lua, side: Value| {
        let Variant::Enum(side) = enum_value(lua, "NormalId", side)? else {
            return Err(Error::runtime("expected an Enum.NormalId"));
        };
        let side = side.to_u32() as usize;
        let axis = glam::Vec3::AXES[side % 3];
        Ok(Vector3(if side < 3 { axis } else { -axis }))
    })?;
    let vectors: Table = lua.globals().get("Vector3")?;
    for name in ["FromNormalId", "fromNormalId"] {
        vectors.set(name, &from_side)?;
    }
    let enums = lua.create_table()?;
    let meta = lua.create_table()?;
    // There are hundreds, so each is only built when first used.
    meta.set(
        "__index",
        lua.create_function(|lua, (enums, key): (Table, String)| {
            let kind = database().enums.get(key.as_str());
            let kind =
                kind.ok_or_else(|| Error::runtime(format!("{key} is not a valid member of Enum")))?;
            let table = enum_table(lua, kind)?;
            enums.raw_set(key, &table)?;
            Ok(table)
        })?,
    )?;
    enums.set_metatable(Some(meta))?;
    lua.set_named_registry_value(ENUMS, &enums)?;
    lua.globals().set("Enum", enums)
}

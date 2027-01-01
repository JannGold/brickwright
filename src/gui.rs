//! What's drawn flat on the screen: the hotbar, health, messages, and simple
//! menus made by scripts.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec2Swizzles, Vec3};
use rbx_dom_weak::types::Variant;

use crate::font::Style;
use crate::player::{self, Player};
use crate::reflect::{self, Prop};
use crate::tree::{Id, Tree};

/// A filled rectangle or a letter, in pixels from the top left.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Rect {
    pub position: [f32; 2],
    pub size: [f32; 2],
    pub color: [f32; 4],
    /// For a letter, where it is in the font's picture. Otherwise the last
    /// two are zero, and the first is how round the corners are.
    pub source: [f32; 4],
}

const WHITE: Vec3 = Vec3::ONE;
const SLOT: Vec2 = Vec2::splat(54.0);
/// The strip for chatting, along the bottom.
const CHAT: f32 = 20.0;
const HEALTH: Vec2 = Vec2::new(170.0, 16.0);
/// How many messages stay on screen.
pub const CHAT_LINES: usize = 8;

fn rect(position: Vec2, size: Vec2, color: Vec3, alpha: f32) -> Rect {
    round(position, size, color, alpha, 0.0)
}

fn round(position: Vec2, size: Vec2, color: Vec3, alpha: f32, corner: f32) -> Rect {
    Rect {
        position: position.to_array(),
        size: size.to_array(),
        color: color.extend(alpha).to_array(),
        source: [corner, 0.0, 0.0, 0.0],
    }
}

/// Writes one line, with its top left corner at `at`.
fn line(out: &mut Vec<Rect>, at: Vec2, style: Style, text: &str, color: Vec3) {
    let mut pen = at + Vec2::new(0.0, style.rise());
    for letter in text.chars() {
        let glyph = style.glyph(letter);
        let [_, _, width, height] = glyph.area;
        if width > 0.0 {
            out.push(Rect {
                position: (pen + glyph.offset).round().to_array(),
                size: [width, height],
                color: color.extend(1.0).to_array(),
                source: glyph.area,
            });
        }
        pen.x += glyph.advance;
    }
}

/// Writes one line with a dark edge, readable on top of anything.
fn outlined(out: &mut Vec<Rect>, at: Vec2, style: Style, text: &str, color: Vec3) {
    for edge in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
        line(out, at + edge, style, text, Vec3::ZERO);
    }
    line(out, at, style, text, color);
}

/// Writes lines within an area. `align` goes from 0 for the left or top to 1
/// for the right or bottom.
fn block(
    out: &mut Vec<Rect>,
    (at, size): (Vec2, Vec2),
    align: Vec2,
    style: Style,
    lines: &[String],
    color: Vec3,
) {
    let room = size.y - lines.len() as f32 * style.line();
    for (row, words) in lines.iter().enumerate() {
        let x = (size.x - style.width(words)) * align.x;
        let y = room * align.y + row as f32 * style.line();
        line(out, at + Vec2::new(x, y), style, words, color);
    }
}

const MIDDLE: Vec2 = Vec2::splat(0.5);

/// How far away names can be read, in studs.
const READABLE: f32 = 100.0;

/// The names of characters, and of anything else with a `Humanoid` and a
/// head, such as labelled buttons: what to write, where in the world, and
/// how healthy it is if that matters.
pub fn names(tree: &Tree, player: Option<&Player>, eye: Vec3) -> Vec<(String, Vec3, Option<f32>)> {
    let own = player.and_then(|p| player::character(tree, p.id));
    let all = tree.humanoids().into_iter();
    all.filter(|&(_, model)| Some(model) != own)
        .filter_map(|(humanoid, model)| {
            let head = tree.part(tree.find_child(model, "Head")?)?;
            let spot = head.position + Vec3::Y * (player::extents(head).y + 1.0);
            let near = spot.distance(eye) < READABLE;
            let most = tree.number(humanoid, "MaxHealth");
            let alive = tree.find_child(model, "Torso").is_some() && most > 0.0;
            let share = alive.then(|| (tree.health(humanoid) / most).clamp(0.0, 1.0));
            near.then(|| (tree.name(model).to_string(), spot, share))
        })
        .collect()
}

/// Writes a name in the world, given where its bottom middle is on screen.
pub fn name_tag(out: &mut Vec<Rect>, at: Vec2, name: &str, health: Option<f32>) {
    let style = Style::new(14.0, true);
    let corner = at - Vec2::new(style.width(name) / 2.0, style.line() + 6.0);
    outlined(out, corner.round(), style, name, WHITE);
    if let Some(share) = health {
        let size = Vec2::new(50.0, 4.0);
        let at = (at - Vec2::new(size.x / 2.0, 5.0)).round();
        out.push(rect(at - 1.0, size + 2.0, Vec3::ZERO, 0.7));
        out.push(rect(at, size, Vec3::new(0.75, 0.1, 0.05), 1.0));
        let green = Vec2::new(size.x * share, size.y);
        out.push(rect(at, green, Vec3::new(0.3, 0.8, 0.1), 1.0));
    }
}

/// Menus start below a bar across the top. Old ones put buttons on it, by
/// going above zero.
const BAR: f32 = 20.0;

/// Where something in a menu is and how big, in pixels.
pub fn placed(tree: &Tree, id: Id, screen: Vec2) -> (Vec2, Vec2) {
    if !tree.is_a(id, "GuiObject") {
        // Scripts count from below the bar.
        return (Vec2::ZERO, screen - Vec2::Y * BAR);
    }
    let outer = tree.parent(id).map(|p| placed(tree, p, screen));
    let (at, size) = outer.unwrap_or((Vec2::ZERO, screen - Vec2::Y * BAR));
    (
        at + measure(tree, id, "Position", size),
        measure(tree, id, "Size", size),
    )
}

fn measure(tree: &Tree, id: Id, name: &str, outer: Vec2) -> Vec2 {
    match tree.prop(id, name) {
        Some(Prop::Value(Variant::UDim2(d))) => {
            outer * Vec2::new(d.x.scale, d.y.scale)
                + Vec2::new(d.x.offset as f32, d.y.offset as f32)
        }
        _ => Vec2::ZERO,
    }
}

pub fn draw(tree: &Tree, player: Option<&Player>, screen: Vec2) -> Vec<Rect> {
    let mut out = Vec::new();
    if let Some(player) = player {
        menus(tree, player.id, screen, &mut |id, at, size| {
            item(tree, id, at, size, &mut out)
        });
        hotbar(tree, player, screen, &mut out);
        health(tree, player, screen, &mut out);
        chat(player, screen, &mut out);
    }
    for class in ["Message", "Hint"] {
        let shown = tree.notices().iter().rev().find_map(|&id| {
            let live = tree.class(id) == class
                && (tree.is_descendant_of(id, tree.workspace())
                    || player.is_some_and(|p| tree.is_descendant_of(id, p.id)));
            string(tree, id, "Text").filter(|t| live && !t.is_empty())
        });
        let Some(words) = shown else { continue };
        let (top, height, size) = if class == "Message" {
            ((screen.y - 90.0) / 2.0, 90.0, 24.0)
        } else {
            (BAR, 24.0, 14.0)
        };
        let area = (Vec2::new(0.0, top), Vec2::new(screen.x, height));
        out.push(rect(area.0, area.1, Vec3::ZERO, 0.55));
        let style = Style::new(size, true);
        let lines = style.wrap(words, screen.x - 20.0);
        block(&mut out, area, MIDDLE, style, &lines, WHITE);
    }
    // On top of hints, which would hide the headings.
    if let Some(player) = player {
        players(tree, player, screen, &mut out);
    }
    if let Some(player) = player
        && (player.facing.is_some() || player.aims(tree))
    {
        crosshair(player.cursor, &mut out);
    }
    out
}

/// Where each hotbar slot is.
fn slots(player: &Player, screen: Vec2) -> impl Iterator<Item = (Id, Vec2)> {
    let gap = 4.0;
    let width = player.slots.len() as f32 * (SLOT.x + gap) - gap;
    let left = ((screen.x - width) / 2.0).round();
    let top = screen.y - CHAT - HEALTH.y - 14.0 - SLOT.y;
    let slots = player.slots.iter().enumerate();
    slots.map(move |(i, &id)| (id, Vec2::new(left + i as f32 * (SLOT.x + gap), top)))
}

fn hotbar(tree: &Tree, player: &Player, screen: Vec2, out: &mut Vec<Rect>) {
    for (i, (id, at)) in slots(player, screen).enumerate() {
        let (edge, back) = if player::is_held(tree, player, id) {
            (Vec3::new(0.85, 0.1, 0.1), 0.75)
        } else {
            (Vec3::splat(0.45), 0.5)
        };
        out.push(round(at, SLOT, edge, 0.9, 4.0));
        out.push(round(at + 2.0, SLOT - 4.0, Vec3::splat(0.03), 1.0, 3.0));
        // Lighter when it's put away.
        let glow = Vec3::new(0.35, 0.4, 0.48);
        out.push(round(at + 2.0, SLOT - 4.0, glow, 1.0 - back, 3.0));
        let style = Style::new(12.0, false);
        let mut lines = style.wrap(player::tool_name(tree, id), SLOT.x - 6.0);
        lines.truncate(3);
        let area = (at + Vec2::new(0.0, 8.0), SLOT - Vec2::new(0.0, 8.0));
        block(out, area, MIDDLE, style, &lines, WHITE);
        let number = ((i + 1) % 10).to_string();
        let corner = at + Vec2::new(4.0, 1.0);
        outlined(out, corner, Style::new(14.0, true), &number, WHITE);
    }
}

fn health(tree: &Tree, player: &Player, screen: Vec2, out: &mut Vec<Rect>) {
    let humanoid =
        player::character(tree, player.id).and_then(|model| tree.child_of_class(model, "Humanoid"));
    let Some(humanoid) = humanoid else { return };
    let (now, most) = (tree.health(humanoid), tree.number(humanoid, "MaxHealth"));
    let share = if most > 0.0 {
        (now / most).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let at = Vec2::new(
        ((screen.x - HEALTH.x) / 2.0).round(),
        screen.y - CHAT - HEALTH.y - 7.0,
    );
    let color = if share > 0.5 {
        Vec3::new(0.05, 0.5, 0.05)
    } else if share > 0.25 {
        Vec3::new(0.75, 0.55, 0.05)
    } else {
        Vec3::new(0.7, 0.08, 0.05)
    };
    out.push(round(at - 2.0, HEALTH + 4.0, Vec3::splat(0.04), 0.9, 3.0));
    let full = Vec2::new((HEALTH.x * share).round(), HEALTH.y);
    out.push(rect(at, full, color, 1.0));
    // A shine along the top half.
    let shine = Vec2::new(full.x, (HEALTH.y / 2.0).round());
    out.push(rect(at, shine, WHITE, 0.16));
    let style = Style::new(12.0, true);
    let words = "HEALTH";
    let end = at + Vec2::new(HEALTH.x - style.width(words) - 6.0, 1.0);
    outlined(out, end, style, words, WHITE);
}

/// Who's playing, by team, with their scores.
fn players(tree: &Tree, player: &Player, screen: Vec2, out: &mut Vec<Rect>) {
    const ROW: f32 = 18.0;
    const SCORE: f32 = 64.0;
    let scores: Vec<(&str, String)> = tree
        .find_child(player.id, "leaderstats")
        .map(|stats| tree.children(stats))
        .unwrap_or_default()
        .iter()
        .filter_map(|&id| {
            let value = match tree.prop(id, "Value")? {
                Prop::Value(Variant::String(words)) => words.clone(),
                Prop::Value(value) => reflect::as_number(value)?.to_string(),
                Prop::Instance(_) => return None,
            };
            Some((tree.name(id), value))
        })
        .take(4)
        .collect();
    let teams: Vec<Id> = tree
        .find_service("Teams")
        .map(|all| tree.children(all))
        .unwrap_or_default()
        .iter()
        .copied()
        .filter(|&t| tree.class(t) == "Team")
        .collect();
    let width = 180.0 + scores.len() as f32 * SCORE;
    let left = screen.x - width - 4.0;
    let (bold, plain) = (Style::new(14.0, true), Style::new(12.0, true));
    let mut y = 4.0;
    let mut back = |out: &mut Vec<Rect>, color: Vec3, alpha: f32| {
        let at = Vec2::new(left, y);
        out.push(rect(at, Vec2::new(width, ROW), color, alpha));
        y += ROW;
        at
    };
    let columns = |out: &mut Vec<Rect>, at: Vec2, words: &mut dyn Iterator<Item = &str>| {
        for (i, words) in words.enumerate() {
            let room = SCORE - 6.0;
            let fits = plain.wrap(words, room).into_iter().next();
            let fits = fits.unwrap_or_default();
            let right = 180.0 + (i + 1) as f32 * SCORE - 6.0;
            let x = right - plain.width(&fits);
            outlined(out, at + Vec2::new(x, 2.0), plain, &fits, WHITE);
        }
    };
    let dark = Vec3::splat(0.12);
    if !scores.is_empty() {
        let at = back(out, dark, 0.75);
        columns(out, at, &mut scores.iter().map(|s| s.0));
    }
    let me = |out: &mut Vec<Rect>, at: Vec2| {
        let name = tree.name(player.id);
        outlined(out, at + Vec2::new(20.0, 2.0), plain, name, WHITE);
        columns(out, at, &mut scores.iter().map(|s| &s.1[..]));
    };
    let mine = tree.color(player.id, "TeamColor");
    let neutral = tree.flag(player.id, "Neutral", true);
    let mut shown = false;
    for team in teams {
        let color = tree.color(team, "TeamColor");
        let tint = color.map_or(dark, |c| {
            let c = c.to_color3uint8();
            Vec3::new(c.r.into(), c.g.into(), c.b.into()) / 255.0
        });
        let at = back(out, tint, 0.75);
        outlined(out, at + Vec2::new(6.0, 1.0), bold, tree.name(team), WHITE);
        if !neutral && !shown && color == mine {
            shown = true;
            let at = back(out, dark, 0.55);
            me(out, at);
        }
    }
    if !shown {
        let at = back(out, dark, 0.55);
        me(out, at);
    }
}

fn chat(player: &Player, screen: Vec2, out: &mut Vec<Rect>) {
    let style = Style::new(14.0, true);
    for (row, (name, words)) in player.said.iter().enumerate() {
        let at = Vec2::new(8.0, 8.0 + row as f32 * (style.line() + 2.0));
        let name = format!("{name}:  ");
        outlined(out, at, style, &name, Vec3::new(1.0, 0.8, 0.3));
        let after = at + Vec2::new(style.width(&name), 0.0);
        outlined(out, after, style, words, WHITE);
    }
    let at = Vec2::new(0.0, screen.y - CHAT);
    let style = Style::new(14.0, false);
    let alpha = if player.typing.is_some() { 0.9 } else { 0.7 };
    out.push(rect(
        at,
        Vec2::new(screen.x, CHAT),
        Vec3::splat(0.08),
        alpha,
    ));
    let words = match &player.typing {
        Some(words) => {
            // Keep the end in view.
            let mut words = &words[..];
            while style.width(words) > screen.x - 20.0 {
                words = &words[words.chars().next().map_or(0, char::len_utf8)..];
            }
            format!("{words}|")
        }
        None => "To chat click here or press the \"/\" key".into(),
    };
    let color = Vec3::new(1.0, 1.0, 0.8);
    line(out, at + Vec2::new(6.0, 2.0), style, &words, color);
}

/// Whether this spot is on the strip for chatting.
pub fn is_chat(screen: Vec2, spot: Vec2) -> bool {
    spot.y >= screen.y - CHAT
}

/// The hotbar slot at this spot, counting from zero.
pub fn slot_at(player: &Player, screen: Vec2, spot: Vec2) -> Option<usize> {
    slots(player, screen).position(|(_, at)| spot.cmpge(at).all() && spot.cmplt(at + SLOT).all())
}

fn crosshair(at: Vec2, out: &mut Vec<Rect>) {
    let at = at.round();
    for (grow, color) in [(1.0, Vec3::ZERO), (0.0, WHITE)] {
        for side in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
            let middle = at + side * 10.0;
            let half = side.abs() * 5.0 + side.yx().abs() + grow;
            out.push(rect(middle - half, half * 2.0, color, 0.9));
        }
        out.push(rect(
            at - 1.0 - grow,
            Vec2::splat(2.0 + grow * 2.0),
            color,
            0.9,
        ));
    }
}

fn string<'a>(tree: &'a Tree, id: Id, name: &str) -> Option<&'a str> {
    match tree.prop(id, name)? {
        Prop::Value(Variant::String(s)) => Some(s),
        _ => None,
    }
}

fn color(tree: &Tree, id: Id, name: &str, default: Vec3) -> Vec3 {
    match tree.prop(id, name) {
        Some(Prop::Value(Variant::Color3(c))) => Vec3::new(c.r, c.g, c.b),
        _ => default,
    }
}

/// Goes through every visible menu item, from back to front, with its
/// position and size in pixels.
fn menus(tree: &Tree, player: Id, screen: Vec2, visit: &mut dyn FnMut(Id, Vec2, Vec2)) {
    let Some(home) = tree.child_of_class(player, "PlayerGui") else {
        return;
    };
    // Later children go on top, so they're pushed first and come out last.
    let mut pending: Vec<(Id, Vec2, Vec2)> = Vec::new();
    let screens = tree.children(home).iter().rev();
    let screens = screens.filter(|&&id| matches!(tree.class(id), "ScreenGui" | "GuiMain"));
    let (corner, room) = (Vec2::Y * BAR, screen - Vec2::Y * BAR);
    pending.extend(screens.map(|&id| (id, corner, room)));
    while let Some((id, at, size)) = pending.pop() {
        let (at, size) = if tree.is_a(id, "GuiObject") {
            if !tree.flag(id, "Visible", true) {
                continue;
            }
            let place = (
                at + measure(tree, id, "Position", size),
                measure(tree, id, "Size", size),
            );
            visit(id, place.0, place.1);
            place
        } else {
            (at, size)
        };
        pending.extend(
            tree.children(id)
                .iter()
                .rev()
                .map(|&child| (child, at, size)),
        );
    }
}

/// An enumerated property's number.
pub fn choice(tree: &Tree, id: Id, name: &str) -> Option<u32> {
    match tree.prop(id, name)? {
        Prop::Value(Variant::Enum(value)) => Some(value.to_u32()),
        _ => None,
    }
}

fn item(tree: &Tree, id: Id, at: Vec2, size: Vec2, out: &mut Vec<Rect>) {
    let is_image = tree.is_a(id, "ImageLabel") || tree.is_a(id, "ImageButton");
    let clear = tree.number(id, "BackgroundTransparency").clamp(0.0, 1.0);
    let back = color(tree, id, "BackgroundColor3", Vec3::splat(0.64));
    if clear < 1.0 {
        out.push(rect(at, size, back, 1.0 - clear));
    }
    if is_image
        && tree
            .children(id)
            .iter()
            .all(|&c| !tree.is_a(c, "GuiObject"))
    {
        // Pictures aren't available, so show what this one is called.
        out.push(rect(at, size, Vec3::splat(0.25), 0.8));
        let named = Some(id).filter(|&i| !tree.name(i).starts_with("Image"));
        let name = named
            .or_else(|| tree.parent(id))
            .map_or("", |i| tree.name(i));
        let style = Style::new(10.0, false);
        let mut lines = style.wrap(name, size.x - 2.0);
        lines.truncate(3);
        block(out, (at, size), MIDDLE, style, &lines, WHITE);
    } else if let Some(words) = string(tree, id, "Text")
        && tree.number(id, "TextTransparency") < 1.0
    {
        // `FontSize` counts through these.
        const PIXELS: [f32; 10] = [8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 18.0, 24.0, 36.0, 48.0];
        let pixels = choice(tree, id, "FontSize").and_then(|n| PIXELS.get(n as usize));
        // 2 is Arial Bold.
        let bold = choice(tree, id, "Font") == Some(2);
        let style = Style::new(pixels.copied().unwrap_or(10.0), bold);
        let side = |name| match choice(tree, id, name) {
            Some(0) => 0.0,
            Some(1) => 1.0,
            _ => 0.5,
        };
        // Across, 0 is left and 1 is right; down, 0 is top, 1 the middle
        // and 2 the bottom.
        let down = choice(tree, id, "TextYAlignment").map_or(0.5, |n| n as f32 / 2.0);
        let align = Vec2::new(side("TextXAlignment"), down);
        let ink = color(tree, id, "TextColor3", Vec3::splat(0.1));
        // Text runs past the edges unless it's told to wrap. Older maps use
        // the shorter name.
        let wraps = tree.flag(id, "TextWrapped", false) || tree.flag(id, "TextWrap", false);
        let lines = if wraps {
            style.wrap(words, size.x)
        } else {
            words.lines().map(str::to_string).collect()
        };
        block(out, (at, size), align, style, &lines, ink);
    }
}

/// Writes what a picture in the world would show, given the middle of it
/// and its size on the screen.
pub fn caption(out: &mut Vec<Rect>, at: Vec2, room: Vec2, words: &[String]) {
    const LARGEST: f32 = 36.0;
    const READABLE: f32 = 7.0;
    let style = Style::new(20.0, true);
    let widest = words.iter().map(|w| style.width(w)).fold(1.0, f32::max);
    let fits = (room.x * 0.9 / widest * 20.0).min(room.y * 0.8 / words.len() as f32);
    let size = fits.min(LARGEST).floor();
    if size < READABLE {
        return;
    }
    let style = Style::new(size, true);
    let top = at.y - style.line() * words.len() as f32 / 2.0;
    for (i, words) in words.iter().enumerate() {
        let corner = Vec2::new(
            at.x - style.width(words) / 2.0,
            top + style.line() * i as f32,
        );
        outlined(out, corner.round(), style, words, WHITE);
    }
}

/// The topmost button at this spot.
pub fn button_at(tree: &Tree, player: Id, screen: Vec2, spot: Vec2) -> Option<Id> {
    let mut found = None;
    menus(tree, player, screen, &mut |id, at, size| {
        let inside = spot.cmpge(at).all() && spot.cmplt(at + size).all();
        if inside && tree.is_a(id, "GuiButton") {
            found = Some(id);
        }
    });
    found
}

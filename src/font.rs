//! Letters for flat text, drawn once into a single picture at a few sizes.

use std::collections::HashMap;
use std::sync::LazyLock;

use fontdue::{Font, FontSettings};
use glam::Vec2;

/// How wide and tall the picture is, in pixels.
pub const SHEET: u32 = 1024;
/// The sizes available, in pixels.
const SIZES: [u32; 6] = [10, 12, 14, 18, 24, 36];

#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    /// Where it is in the picture: left, top, width and height.
    pub area: [f32; 4],
    /// From the pen, on the baseline, to its top left corner.
    pub offset: Vec2,
    pub advance: f32,
}

pub struct Sheet {
    /// How solid each pixel is.
    pub pixels: Vec<u8>,
    glyphs: HashMap<(bool, u32, char), Glyph>,
}

pub static SHEET_IMAGE: LazyLock<Sheet> = LazyLock::new(Sheet::new);

impl Sheet {
    fn new() -> Self {
        let load = |bytes: &[u8]| {
            Font::from_bytes(bytes, FontSettings::default()).expect("the built-in font is valid")
        };
        let fonts = [
            (
                false,
                load(include_bytes!("../assets/LiberationSans-Regular.ttf")),
            ),
            (
                true,
                load(include_bytes!("../assets/LiberationSans-Bold.ttf")),
            ),
        ];
        let side = SHEET as usize;
        let mut pixels = vec![0; side * side];
        let mut glyphs = HashMap::new();
        let (mut x, mut y, mut tallest) = (0, 0, 0);
        for (bold, font) in &fonts {
            for size in SIZES {
                for letter in ' '..='~' {
                    let (m, dots) = font.rasterize(letter, size as f32);
                    if x + m.width + 1 > side {
                        (x, y, tallest) = (0, y + tallest + 1, 0);
                    }
                    for (row, line) in dots.chunks(m.width.max(1)).enumerate() {
                        let start = (y + row) * side + x;
                        pixels[start..start + line.len()].copy_from_slice(line);
                    }
                    let glyph = Glyph {
                        area: [x as f32, y as f32, m.width as f32, m.height as f32],
                        offset: Vec2::new(m.xmin as f32, -(m.height as f32 + m.ymin as f32)),
                        advance: m.advance_width,
                    };
                    glyphs.insert((*bold, size, letter), glyph);
                    x += m.width + 1;
                    tallest = tallest.max(m.height);
                }
            }
        }
        Sheet { pixels, glyphs }
    }
}

/// How text looks.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub bold: bool,
    size: u32,
}

impl Style {
    /// The closest size there is that's no bigger than asked for.
    pub fn new(size: f32, bold: bool) -> Self {
        let fits = SIZES.iter().copied().rfind(|&s| s as f32 <= size);
        let size = fits.unwrap_or(SIZES[0]);
        Style { bold, size }
    }

    pub fn glyph(self, letter: char) -> Glyph {
        let glyphs = &SHEET_IMAGE.glyphs;
        let find = |letter| glyphs.get(&(self.bold, self.size, letter));
        *find(letter)
            .or_else(|| find('?'))
            .expect("every size has a question mark")
    }

    pub fn width(self, text: &str) -> f32 {
        text.chars().map(|c| self.glyph(c).advance).sum()
    }

    /// From one line to the next.
    pub fn line(self) -> f32 {
        (self.size as f32 * 1.15).round()
    }

    /// From the top of a line to its baseline.
    pub fn rise(self) -> f32 {
        (self.size as f32 * 0.92).round()
    }

    /// Breaks text into lines that fit, splitting words only if they're too
    /// long by themselves.
    pub fn wrap(self, text: &str, width: f32) -> Vec<String> {
        let mut out = Vec::new();
        for line in text.lines() {
            let mut now = String::new();
            for word in line.split(' ') {
                let space = if now.is_empty() { "" } else { " " };
                if self.width(&format!("{now}{space}{word}")) <= width {
                    now = format!("{now}{space}{word}");
                    continue;
                }
                if !now.is_empty() {
                    out.push(std::mem::take(&mut now));
                }
                for letter in word.chars() {
                    if !now.is_empty() && self.width(&now) + self.glyph(letter).advance > width {
                        out.push(std::mem::take(&mut now));
                    }
                    now.push(letter);
                }
            }
            out.push(now);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping() {
        let style = Style::new(12.0, false);
        let lines = style.wrap("Fishing Rod", style.width("Fishing "));
        assert_eq!(lines, ["Fishing", "Rod"]);
        let lines = style.wrap("Parachutes", 40.0);
        assert!(lines.len() > 1 && lines.concat() == "Parachutes");
        assert!(lines.iter().all(|l| style.width(l) <= 40.0));
        assert_eq!(style.wrap("a\n\nb", 50.0), ["a", "", "b"]);
    }
}

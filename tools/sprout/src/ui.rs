//! Draws a [`View`]. The colours are those of the design kit.
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use crate::app::{Block, Choice, Light, View};
use crate::flash::{Cell, Row};

type Rgb = (u8, u8, u8);

const INK: Rgb = (0x19, 0x15, 0x29);
const FIELD: Rgb = (0x25, 0x20, 0x38);
const LINE: Rgb = (0x43, 0x3b, 0x58);
const FROST: Rgb = (0xf6, 0xf5, 0xfb);
const MUTED: Rgb = (0xc6, 0xc1, 0xd7);
const SIGNAL: Rgb = (0xff, 0x62, 0x2d);
const LILAC: Rgb = (0xb9, 0xb2, 0xff);
const PLANNED: Rgb = (0x7a, 0x3b, 0x2c);
const EMPTY: Rgb = (0x3b, 0x34, 0x50);

const FULL: (u16, u16) = (110, 35);
const COMPACT: (u16, u16) = (80, 24);
/// Longer lines are hard to read.
const TEXT: usize = 60;
const BAR: u16 = 59;

/// How many colours the terminal shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Palette {
    Full,
    Indexed,
    Named,
    None,
}

impl Palette {
    /// `var` reads an environment variable.
    pub fn detect(var: impl Fn(&str) -> Option<String>) -> Self {
        let term = var("TERM").unwrap_or_default();
        let depth = var("COLORTERM").unwrap_or_default();
        if var("NO_COLOR").is_some_and(|v| !v.is_empty()) || term == "dumb" {
            Self::None
        } else if matches!(&depth[..], "truecolor" | "24bit") || term.ends_with("-direct") {
            Self::Full
        } else if term.contains("256color") {
            Self::Indexed
        } else {
            Self::Named
        }
    }

    fn color(self, c: Rgb) -> Color {
        match self {
            Self::Full => Color::Rgb(c.0, c.1, c.2),
            Self::Indexed => Color::Indexed(nearest(c)),
            Self::Named => match c {
                INK => Color::Black,
                FIELD | LINE | EMPTY => Color::DarkGray,
                FROST => Color::White,
                SIGNAL => Color::LightRed,
                PLANNED => Color::Red,
                LILAC => Color::LightBlue,
                _ => Color::Gray,
            },
            Self::None => Color::Reset,
        }
    }

    fn fg(self, c: Rgb) -> Style {
        Style::new().fg(self.color(c))
    }

    fn on(self, fg: Rgb, bg: Rgb) -> Style {
        self.fg(fg).bg(self.color(bg))
    }
}

/// The closest colour of the 6x6x6 cube or the grey ramp of 256-colour terminals.
fn nearest((r, g, b): Rgb) -> u8 {
    let distance = |(x, y, z): (i32, i32, i32)| {
        let (dr, dg, db) = (x - i32::from(r), y - i32::from(g), z - i32::from(b));
        dr * dr + dg * dg + db * db
    };
    let level = |i: i32| if i == 0 { 0 } else { 55 + 40 * i };
    (16..=255u8)
        .min_by_key(|&i| {
            let i = i32::from(i);
            distance(if i >= 232 {
                let grey = 8 + 10 * (i - 232);
                (grey, grey, grey)
            } else {
                let i = i - 16;
                (level(i / 36), level(i / 6 % 6), level(i % 6))
            })
        })
        .unwrap()
}

/// Where the parts of a layout go, relative to its corner.
struct Places {
    size: (u16, u16),
    full: bool,
    scene: bool,
    /// Labels of the receipt, values of the receipt, text below it.
    label: u16,
    value: u16,
    text: u16,
    top: u16,
    keys: (u16, u16),
    map: u16,
}

struct Canvas<'a> {
    buf: &'a mut Buffer,
    origin: Position,
    palette: Palette,
    places: Places,
}

pub fn draw(frame: &mut Frame, view: &View, palette: Palette, seconds: f32) {
    let area = frame.area();
    let fits = |(w, h): (u16, u16)| area.width >= w && area.height >= h;
    let base = palette.on(FROST, INK);
    frame.buffer_mut().set_style(area, base);
    let full = fits(FULL);
    if !full && !fits(COMPACT) {
        let text = format!(
            "This window has {} x {} characters. sprout needs {} x {}.",
            area.width, area.height, COMPACT.0, COMPACT.1
        );
        let width = usize::from(area.width).max(1);
        for (line, y) in wrap(&text, width).iter().zip(area.top()..area.bottom()) {
            frame.buffer_mut().set_stringn(area.x, y, line, width, base);
        }
        return;
    }
    // The picture needs the full colour range.
    let scene = full && palette == Palette::Full;
    let places = if full {
        let left = if scene { 45 } else { 3 };
        Places {
            size: FULL,
            full,
            scene,
            label: left,
            value: left + 11,
            text: left,
            top: 10,
            keys: (left, 27),
            map: 30,
        }
    } else {
        Places {
            size: COMPACT,
            full,
            scene,
            label: 2,
            value: 14,
            text: 14,
            top: 3,
            keys: (2, 22),
            map: 17,
        }
    };
    let origin = Position::new(
        area.x + (area.width - places.size.0) / 2,
        area.y + (area.height - places.size.1) / 2,
    );
    let mut canvas = Canvas {
        buf: frame.buffer_mut(),
        origin,
        palette,
        places,
    };
    let cursor = canvas.view(view, seconds);
    if let Some(at) = cursor {
        frame.set_cursor_position(at);
    }
}

impl Canvas<'_> {
    /// Writes one line and returns the column after it.
    fn put(&mut self, x: u16, y: u16, text: &str, style: Style) -> u16 {
        let room = self.places.size.0.saturating_sub(x);
        let (x, y) = (self.origin.x + x, self.origin.y + y);
        let (end, _) = self.buf.set_stringn(x, y, text, room.into(), style);
        end - self.origin.x
    }

    fn fill(&mut self, x: u16, y: u16, width: u16, height: u16, style: Style) {
        let area = Rect::new(self.origin.x + x, self.origin.y + y, width, height);
        self.buf.set_style(area, style);
    }

    fn view(&mut self, view: &View, seconds: f32) -> Option<Position> {
        self.logo();
        if self.places.scene {
            self.scene(match view.light {
                Light::Off => 0.0,
                Light::Steady => 1.0,
                Light::Pulse => 1.5 - (seconds * std::f32::consts::TAU).cos() / 2.0,
                Light::Bright => 2.0,
            });
        }
        let p = self.palette;
        let (label, value, text) = (self.places.label, self.places.value, self.places.text);
        let mut y = self.places.top;
        for (name, content) in &view.receipt {
            self.put(label, y, name, p.fg(MUTED));
            self.put(value, y, content, p.fg(FROST));
            y += 1;
        }
        if let Some(detail) = &view.detail {
            self.put(value, y, detail, p.fg(MUTED));
            y += 1;
        }
        // The title of a question stands closer to the receipt.
        let gap = if self.places.full && view.detail.is_none() && !view.receipt.is_empty() {
            2
        } else {
            1
        };
        y += gap;
        let bold = p.fg(FROST).add_modifier(Modifier::BOLD);
        self.put(text, y, &view.title, bold);
        let cursor = self.body(&view.body, y + 2);
        self.keys(&view.keys);
        if let Some(rows) = &view.map {
            self.map(rows);
        }
        cursor
    }

    fn body(&mut self, body: &[Block], mut y: u16) -> Option<Position> {
        let p = self.palette;
        let x = self.places.text;
        let end = self.places.keys.1.min(self.places.map) - 1;
        let mut cursor = None;
        for block in body {
            if y >= end {
                break;
            }
            match block {
                Block::Gap => y += 1,
                Block::Text(t) | Block::Muted(t) => {
                    let color = if matches!(block, Block::Text(_)) {
                        FROST
                    } else {
                        MUTED
                    };
                    for line in wrap(t, TEXT) {
                        self.put(x, y, &line, p.fg(color));
                        y += 1;
                    }
                }
                Block::Link(url) => {
                    let style = p.fg(LILAC).add_modifier(Modifier::UNDERLINED);
                    for line in url.as_bytes().chunks(TEXT) {
                        self.put(x, y, &String::from_utf8_lossy(line), style);
                        y += 1;
                    }
                }
                Block::Steps(steps) => {
                    for (i, step) in steps.iter().enumerate() {
                        // A single step is not a sequence.
                        let mut at = x;
                        if steps.len() > 1 {
                            let number = p.fg(SIGNAL).add_modifier(Modifier::BOLD);
                            self.put(x, y, &(i + 1).to_string(), number);
                            at += 3;
                        }
                        self.put(at, y, step, p.fg(FROST));
                        y += 1;
                    }
                }
                Block::Fact(name, text) => {
                    self.put(x, y, name, p.fg(MUTED));
                    self.put(x + 13, y, text, p.fg(FROST));
                    y += 1;
                }
                Block::Key(name, text) => {
                    self.put(x, y, name, p.fg(MUTED));
                    let style = p.fg(LILAC).add_modifier(Modifier::BOLD);
                    self.put(x + 13, y, text, style);
                    y += 1;
                }
                Block::Signal { bars, text } => {
                    self.put(x, y, "Signal", p.fg(MUTED));
                    let mut at = x + 13;
                    for (i, bar) in ["▂", "▄", "▆", "█"].into_iter().enumerate() {
                        if i < *bars || p != Palette::None {
                            let color = if i < *bars { SIGNAL } else { EMPTY };
                            self.put(at, y, bar, p.fg(color));
                        }
                        at += 1;
                    }
                    self.put(at + 1, y, text, p.fg(FROST));
                    y += 1;
                }
                Block::Choices { list, at } => y = self.choices(list, *at, y),
                Block::Fields { list, at } => {
                    for (i, (name, text)) in list.iter().enumerate() {
                        let active = i == *at;
                        let width = 44;
                        let shown = crate::app::shorten(text, width - 2);
                        let mut style = p.on(FROST, if active { LINE } else { FIELD });
                        if p == Palette::None && active {
                            style = style.add_modifier(Modifier::UNDERLINED);
                        }
                        self.put(x, y, name, p.fg(if active { FROST } else { MUTED }));
                        self.fill(x + 13, y, width as u16, 1, style);
                        let after = self.put(x + 14, y, &shown, style);
                        if active {
                            let (x, y) = (self.origin.x + after, self.origin.y + y);
                            cursor = Some(Position::new(x, y));
                        }
                        y += 1;
                    }
                }
            }
        }
        cursor
    }

    fn choices(&mut self, list: &[Choice], at: usize, mut y: u16) -> u16 {
        let p = self.palette;
        let compact = !self.places.full;
        let joined = |c: &Choice| c.lines.join(" ").trim_end().to_owned();
        let single = compact && list.iter().all(|c| joined(c).chars().count() <= 51);
        let (x, width) = if compact {
            (self.places.text - 2, 66)
        } else {
            (self.places.text, BAR)
        };
        for (i, choice) in list.iter().enumerate() {
            let lines = if single {
                vec![joined(choice)]
            } else {
                choice
                    .lines
                    .iter()
                    .filter(|l| !l.is_empty())
                    .cloned()
                    .collect()
            };
            let height = lines.len().max(1) as u16;
            let (mut name, mut text) = (p.fg(FROST), p.fg(MUTED));
            if i == at {
                let mut bar = p.on(INK, SIGNAL);
                if p == Palette::None {
                    bar = bar.add_modifier(Modifier::REVERSED);
                }
                self.fill(x, y, width, height, bar);
                (name, text) = (bar, bar);
            }
            self.put(x + 2, y, &choice.name, name.add_modifier(Modifier::BOLD));
            for (line, y) in lines.iter().zip(y..) {
                self.put(x + 15, y, line, text);
            }
            y += height + u16::from(!compact);
        }
        y - u16::from(!compact)
    }

    fn keys(&mut self, keys: &[(&str, &str)]) {
        let p = self.palette;
        let (mut x, y) = self.places.keys;
        for (key, what) in keys {
            let cap = p.on(FROST, LINE).add_modifier(Modifier::BOLD);
            x = self.put(x, y, &format!(" {key} "), cap);
            x = self.put(x + 1, y, what, p.fg(MUTED)) + 3;
        }
    }

    fn map(&mut self, rows: &[Row]) {
        let p = self.palette;
        let y = self.places.map;
        let full = self.places.full;
        let (name, word, blocks, pitch) = if full { (3, 12, 20, 3) } else { (2, 12, 19, 2) };
        for (i, row) in rows.iter().enumerate() {
            let y = y + i as u16;
            self.put(name, y, row.name, p.fg(FROST));
            let color = match row.word {
                "write" | "done" | "failed" | "erase" => SIGNAL,
                "keep" | "new" | "old" => LILAC,
                _ => MUTED,
            };
            self.put(word, y, row.word, p.fg(color));
            let mut x = blocks;
            for cell in &row.cells {
                let (color, plain) = match cell {
                    Cell::Empty => (EMPTY, "·"),
                    Cell::Kept => (LILAC, "▓"),
                    Cell::Planned => (PLANNED, "░"),
                    Cell::Written => (SIGNAL, "█"),
                };
                let glyph = if p == Palette::None { plain } else { "▆" };
                let glyph = glyph.repeat(if full { 2 } else { 1 });
                self.put(x, y, &glyph, p.fg(color));
                x += pitch;
            }
            if full && i == 0 {
                let scale = "One block is 4 KB, in the slots 64 KB.";
                self.put(x + 2, y, scale, p.fg(MUTED));
            }
        }
    }

    fn logo(&mut self) {
        let p = self.palette;
        if !self.places.full {
            let mark = p.on(INK, SIGNAL).add_modifier(Modifier::BOLD);
            let x = if p == Palette::None {
                2
            } else {
                self.put(2, 1, " P ", mark) + 1
            };
            let bold = p.fg(FROST).add_modifier(Modifier::BOLD);
            self.put(x, 1, "Portsprout", bold);
            return;
        }
        let set = |x: usize, y: usize| {
            let row = LOGO.get(y).map_or(&b""[..], |r| r.as_bytes());
            row.get(x) == Some(&b'#')
        };
        for y in (0..LOGO.len()).step_by(2) {
            for x in 0..LOGO[0].len() {
                let glyph = match (set(x, y), set(x, y + 1)) {
                    (true, true) => "█",
                    (true, false) => "▀",
                    (false, true) => "▄",
                    (false, false) => continue,
                };
                let color = if x < MARK_WIDTH { SIGNAL } else { FROST };
                self.put(3 + x as u16, 1 + y as u16 / 2, glyph, p.fg(color));
            }
        }
    }

    /// The product with its light: 0 off, 1 small and steady, 2 bright.
    fn scene(&mut self, light: f32) {
        for y in 0..SIDE / 2 {
            for x in 0..SIDE {
                let color = |y| self.palette.color(pixel(x, y, light));
                let style = Style::new().fg(color(2 * y)).bg(color(2 * y + 1));
                self.put(x as u16, 9 + y as u16, "▀", style);
            }
        }
    }
}

/// The Air concept of the design kit (`design/concepts.jpg`), reduced to 40 x 40
/// pixels of three bytes. The status light is painted over it.
static AIR: &[u8; SIDE * SIDE * 3] = include_bytes!("../assets/air.rgb");
const SIDE: usize = 40;

fn pixel(x: usize, y: usize, light: f32) -> Rgb {
    let at = (y * SIDE + x) * 3;
    let base = [AIR[at], AIR[at + 1], AIR[at + 2]].map(f32::from);
    let distance =
        (x as f32 + 0.5 - 0.477 * SIDE as f32).hypot(y as f32 + 0.5 - 0.494 * SIDE as f32);
    let lit = |hot: [f32; 3], radius: f32| {
        let body = if distance < 2.6 {
            [214.0, 201.0, 187.0]
        } else {
            base
        };
        let (glow, amount) = if distance < 1.1 {
            (hot, 1.0)
        } else {
            let fade = (1.0 - (distance - 1.1) / radius).max(0.0);
            ([255.0, 122.0, 45.0], 0.75 * fade)
        };
        mix(body, glow, amount)
    };
    let small = lit([255.0, 150.0, 60.0], 2.4);
    let color = if light < 1.0 {
        match distance {
            d if d < 1.0 => [150.0, 136.0, 128.0],
            d if d < 2.6 => [214.0, 201.0, 187.0],
            _ => base,
        }
    } else {
        mix(small, lit([255.0, 214.0, 120.0], 3.6), light - 1.0)
    };
    let [r, g, b] = color.map(|v| v.round().clamp(0.0, 255.0) as u8);
    (r, g, b)
}

fn mix(a: [f32; 3], b: [f32; 3], amount: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] * (1.0 - amount) + b[i] * amount)
}

/// Breaks at spaces. Longer words are cut by the edge.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let line = lines.last_mut().unwrap();
        if line.is_empty() {
            line.push_str(word);
        } else if line.chars().count() + 1 + word.chars().count() <= width {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(word.to_owned());
        }
    }
    lines
}

const MARK_WIDTH: usize = 17;
/// The mark and the wordmark, two pixel rows per line of text.
static LOGO: [&str; 14] = [
    "###########........................................................................",
    "#############......######..........................................................",
    "##############.....#######...............##.....................................##.",
    "###.#.#.#.####.....##...##...............##.....................................##.",
    "###.#.#.#.#####....##...##..####..##.##.####..#####.#####..##.##..####..##..##.####",
    "###.......#####....#######.######.#####.####.######.######.#####.######.##..##.####",
    "###.......#####....######..##..##.###....##..##.....##..##.###...##..##.##..##..##.",
    "####.....#####.....##......##..##.##.....##...####..##..##.##....##..##.##..##..##.",
    "##############.....##......##..##.##.....##......##.##..##.##....##..##.##..##..##.",
    "#############......##......######.##.....###.######.######.##....######.######..###",
    "###########........##.......####..##......##.#####..#####..##.....####...#####...##",
    "#####...............................................##.............................",
    "###.................................................##.............................",
    "#...................................................##.............................",
];

//! Draws a [`View`]. The background stays that of the terminal.
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use crate::app::{Block, Choice, Sign, Stage, Step, View};
use crate::flash::{Cell, Row};
use crate::fleet::{self, Mark};
use crate::store::LONGEST_NAME;

type Rgb = (u8, u8, u8);

/// What a colour means.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Text,
    Muted,
    /// Not possible yet.
    Disabled,
    Border,
    /// The mark, the selected row and the current step.
    Signal,
    OnSignal,
    /// The background of the selected row and of fields.
    Select,
    Info,
    Works,
    Attention,
    Failed,
    Planned,
    Empty,
}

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
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub palette: Palette,
    /// The terminal has a light background.
    pub light: bool,
}

impl Theme {
    fn rgb(self, token: Token) -> Rgb {
        let (dark, light) = match token {
            Token::Text => ((0xf6, 0xf5, 0xfb), (0x19, 0x15, 0x29)),
            Token::Muted => ((0xae, 0xa8, 0xc2), (0x5f, 0x5a, 0x70)),
            Token::Disabled => ((0x8a, 0x83, 0x9e), (0x69, 0x65, 0x79)),
            Token::Border => ((0x4d, 0x45, 0x66), (0xbd, 0xb8, 0xcd)),
            Token::Signal => ((0xff, 0x62, 0x2d), (0xb3, 0x38, 0x0f)),
            Token::OnSignal => ((0x19, 0x15, 0x29), (0xff, 0xff, 0xff)),
            Token::Select => ((0x2f, 0x29, 0x47), (0xe4, 0xe0, 0xf1)),
            Token::Info => ((0xb9, 0xb2, 0xff), (0x57, 0x35, 0xbd)),
            Token::Works => ((0x7b, 0xd3, 0xa4), (0x17, 0x69, 0x3f)),
            Token::Attention => ((0xf2, 0xc1, 0x4e), (0x7d, 0x52, 0x00)),
            Token::Failed => ((0xff, 0x8a, 0x9f), (0xad, 0x12, 0x36)),
            Token::Planned => ((0x7a, 0x3b, 0x2c), (0xe2, 0xa8, 0x93)),
            Token::Empty => ((0x3b, 0x34, 0x50), (0xd3, 0xcf, 0xe0)),
        };
        if self.light { light } else { dark }
    }

    fn color(self, token: Token) -> Color {
        let pick = |dark, light| if self.light { light } else { dark };
        match self.palette {
            Palette::None => Color::Reset,
            // The terminal knows best which text fits its background.
            _ if token == Token::Text => Color::Reset,
            Palette::Full => {
                let (r, g, b) = self.rgb(token);
                Color::Rgb(r, g, b)
            }
            Palette::Indexed => Color::Indexed(nearest(self.rgb(token))),
            Palette::Named => match token {
                Token::Text | Token::Muted | Token::Select => Color::Reset,
                Token::Disabled | Token::Border | Token::Empty => Color::DarkGray,
                Token::Signal => pick(Color::LightRed, Color::Red),
                Token::OnSignal => pick(Color::Black, Color::White),
                Token::Info => pick(Color::LightBlue, Color::Blue),
                Token::Works => Color::Green,
                Token::Attention => pick(Color::Yellow, Color::Magenta),
                Token::Failed => pick(Color::LightMagenta, Color::Red),
                Token::Planned => Color::Red,
            },
        }
    }

    fn fg(self, token: Token) -> Style {
        Style::new().fg(self.color(token))
    }

    fn bold(self, token: Token) -> Style {
        self.fg(token).add_modifier(Modifier::BOLD)
    }

    fn has_shades(self) -> bool {
        matches!(self.palette, Palette::Full | Palette::Indexed)
    }

    /// The selected row or a field. Its text gets a colour of its own, in case
    /// the background of the terminal was judged wrongly.
    fn selected(self) -> Style {
        if !self.has_shades() {
            return Style::new();
        }
        let (r, g, b) = self.rgb(Token::Text);
        let text = match self.palette {
            Palette::Full => Color::Rgb(r, g, b),
            _ => Color::Indexed(nearest((r, g, b))),
        };
        Style::new().fg(text).bg(self.color(Token::Select))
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

const SMALLEST: (u16, u16) = (80, 24);
/// From this size on the steps stand beside the question.
const WIDE: (u16, u16) = (100, 30);
/// The column after the label of a fact, a field or a choice.
const VALUE: u16 = 13;
const METER: u16 = 60;

/// Where the parts of a layout go.
struct Places {
    wide: bool,
    /// First column of the question, and its width.
    text: u16,
    width: u16,
    title: u16,
    map: u16,
    keys: u16,
}

struct Canvas<'a> {
    buf: &'a mut Buffer,
    area: Rect,
    theme: Theme,
    places: Places,
}

/// Says so and returns false if the window is too small.
fn has_room(frame: &mut Frame) -> bool {
    let area = frame.area();
    let fits = area.width >= SMALLEST.0 && area.height >= SMALLEST.1;
    if !fits {
        let text = format!(
            "This window has {} x {} characters. sprout needs {} x {}.",
            area.width, area.height, SMALLEST.0, SMALLEST.1
        );
        let width = usize::from(area.width).max(1);
        for (line, y) in wrap(&text, width).iter().zip(area.top()..area.bottom()) {
            let buf = frame.buffer_mut();
            buf.set_stringn(area.x, y, line, width, Style::new());
        }
    }
    fits
}

/// Draws the list of boards.
pub fn draw_fleet(frame: &mut Frame, view: &fleet::View, theme: Theme) {
    if !has_room(frame) {
        return;
    }
    let area = frame.area();
    let keys = area.height - 2;
    let mut canvas = Canvas {
        buf: frame.buffer_mut(),
        area,
        theme,
        places: Places {
            wide: false,
            text: 4,
            width: 74,
            title: 3,
            map: keys,
            keys,
        },
    };
    if let Some(at) = canvas.fleet(view) {
        frame.set_cursor_position(at);
    }
}

pub fn draw(frame: &mut Frame, view: &View, theme: Theme) {
    if !has_room(frame) {
        return;
    }
    let area = frame.area();
    let fits = |(w, h): (u16, u16)| area.width >= w && area.height >= h;
    let places = if fits(WIDE) {
        Places {
            wide: true,
            text: 38,
            width: 60,
            title: 4,
            map: 21,
            keys: area.height - 2,
        }
    } else {
        Places {
            wide: false,
            text: 4,
            width: 74,
            title: 5,
            map: 17,
            keys: area.height - 2,
        }
    };
    let mut canvas = Canvas {
        buf: frame.buffer_mut(),
        area,
        theme,
        places,
    };
    if let Some(at) = canvas.view(view) {
        frame.set_cursor_position(at);
    }
}

impl Canvas<'_> {
    /// Writes one line and returns the column after it.
    fn put(&mut self, x: u16, y: u16, text: &str, style: Style) -> u16 {
        let room = self.area.width.saturating_sub(x);
        let (at, y) = (self.area.x + x, self.area.y + y);
        let (end, _) = self.buf.set_stringn(at, y, text, room.into(), style);
        end - self.area.x
    }

    fn fill(&mut self, x: u16, y: u16, width: u16, height: u16, style: Style) {
        let area = Rect::new(self.area.x + x, self.area.y + y, width, height);
        self.buf.set_style(area, style);
    }

    fn view(&mut self, view: &View) -> Option<Position> {
        let t = self.theme;
        self.header("over USB", view.private);
        if self.places.wide {
            self.rail(&view.steps);
        } else if let Some(i) = view.steps.iter().position(|s| s.stage == Stage::Now) {
            let at = self.put(4, 3, view.steps[i].name, t.bold(Token::Text));
            let count = format!("{} of {}", i + 1, view.steps.len());
            self.put(at + 2, 3, &count, t.fg(Token::Muted));
        }
        let (mut x, y) = (self.places.text, self.places.title);
        if let Some(sign) = view.sign {
            let (glyph, token) = glyph(sign);
            x = self.put(x, y, glyph, t.bold(token)) + 1;
        }
        self.put(x, y, &view.title, t.bold(Token::Text));
        let cursor = self.body(&view.body, y + 2);
        self.keys(&view.keys);
        if let Some(rows) = &view.map {
            self.map(rows);
        }
        cursor
    }

    fn fleet(&mut self, view: &fleet::View) -> Option<Position> {
        let t = self.theme;
        self.header("on your network", view.private);
        let (x, y) = (self.places.text, self.places.title);
        self.put(x, y, &view.title, t.bold(Token::Text));
        // The heading, the longest text about a board and a message stay below the list.
        let room = usize::from(self.area.height - 19);
        let first = (view.at + 1).saturating_sub(room);
        let service = x + LONGEST_NAME as u16 + 2;
        let (bars, state) = (service + 11, service + 27);
        let mut y = y + 2;
        for (i, line) in view.lines.iter().enumerate().skip(first).take(room) {
            let (mut name, mut text) = (t.bold(Token::Text), t.fg(Token::Muted));
            if i == view.at {
                let row = t.selected();
                self.fill(x - 2, y, self.places.width + 2, 1, row);
                self.put(x - 2, y, "›", t.bold(Token::Signal));
                (name, text) = (row.add_modifier(Modifier::BOLD), row);
            }
            self.put(x, y, &line.name, name);
            self.put(service, y, &line.service, text);
            if let Some((count, words)) = &line.signal {
                self.bars(bars, y, *count);
                self.put(bars + 5, y, words, text);
            }
            let (glyph, token) = match line.sign {
                Mark::Quiet => ("·", Token::Muted),
                Mark::Ready => ("↑", Token::Signal),
                Mark::Of(sign) => glyph(sign),
            };
            self.put(state, y, glyph, t.bold(token));
            self.put(state + 2, y, &line.state, text);
            y += 1;
        }
        if view.lines.len() > room {
            let text = format!("{} to {} of {}", first + 1, first + room, view.lines.len());
            self.put(x, y, &text, t.fg(Token::Muted));
        }
        if !view.lines.is_empty() {
            y += 1;
        }
        self.put(x, y, &view.heading, t.bold(Token::Text));
        let cursor = self.body(&view.body, y + u16::from(!view.heading.is_empty()));
        self.keys(&view.keys);
        cursor
    }

    fn bars(&mut self, x: u16, y: u16, count: usize) {
        let t = self.theme;
        for (i, bar) in ["▂", "▄", "▆", "█"].into_iter().enumerate() {
            let at = x + i as u16;
            if i < count {
                self.put(at, y, bar, t.fg(Token::Signal));
            } else if t.palette != Palette::None {
                self.put(at, y, bar, t.fg(Token::Empty));
            }
        }
    }

    fn header(&mut self, what: &str, private: bool) {
        let t = self.theme;
        let mark = match t.palette {
            Palette::None => t.bold(Token::Text).add_modifier(Modifier::REVERSED),
            _ => t.bold(Token::OnSignal).bg(t.color(Token::Signal)),
        };
        let x = self.put(2, 1, " P ", mark);
        let x = self.put(x + 2, 1, "Portsprout", t.bold(Token::Text));
        self.put(x + 3, 1, what, t.fg(Token::Muted));
        let (text, style) = if private {
            ("Privacy on", t.bold(Token::Attention))
        } else {
            ("Privacy off", t.fg(Token::Disabled))
        };
        self.put(self.area.width - 2 - text.len() as u16, 1, text, style);
    }

    fn rail(&mut self, steps: &[Step]) {
        let t = self.theme;
        for (i, step) in steps.iter().enumerate() {
            let y = 4 + 2 * i as u16;
            let (sign, name) = match step.stage {
                Stage::Done => (("●", t.fg(Token::Signal)), t.fg(Token::Text)),
                Stage::Now => (("›", t.bold(Token::Signal)), t.bold(Token::Text)),
                Stage::Later => (("○", t.fg(Token::Disabled)), t.fg(Token::Disabled)),
            };
            self.put(2, y, sign.0, sign.1);
            self.put(4, y, step.name, name);
            self.put(13, y, &step.answer, t.fg(Token::Muted));
            if i + 1 < steps.len() {
                let line = if step.stage == Stage::Done {
                    Token::Signal
                } else {
                    Token::Border
                };
                self.put(2, y + 1, "│", t.fg(line));
            }
        }
    }

    fn body(&mut self, body: &[Block], mut y: u16) -> Option<Position> {
        let t = self.theme;
        let x = self.places.text;
        let width = usize::from(self.places.width);
        let mut cursor = None;
        for block in body {
            // The last line above the map stays empty.
            if y >= self.places.map - 1 {
                break;
            }
            match block {
                Block::Gap => y += 1,
                Block::Text(text) => y = self.paragraph(text, y, t.fg(Token::Text)),
                Block::Muted(text) => y = self.paragraph(text, y, t.fg(Token::Muted)),
                Block::Link(url) => {
                    let style = t.fg(Token::Info).add_modifier(Modifier::UNDERLINED);
                    let all: Vec<char> = url.chars().collect();
                    for line in all.chunks(width) {
                        self.put(x, y, &String::from_iter(line), style);
                        y += 1;
                    }
                }
                Block::Steps(steps) => {
                    for (i, step) in steps.iter().enumerate() {
                        // A single step is not a sequence.
                        let mut at = x;
                        if steps.len() > 1 {
                            self.put(x, y, &(i + 1).to_string(), t.bold(Token::Signal));
                            at += 3;
                        }
                        self.put(at, y, step, t.fg(Token::Text));
                        y += 1;
                    }
                }
                Block::Fact(name, text) => {
                    self.put(x, y, name, t.fg(Token::Muted));
                    self.put(x + VALUE, y, text, t.fg(Token::Text));
                    y += 1;
                }
                Block::Key(name, text) => {
                    self.put(x, y, name, t.fg(Token::Muted));
                    self.put(x + VALUE, y, text, t.bold(Token::Info));
                    y += 1;
                }
                Block::Meter { done, total } => {
                    let part = u64::from(*done) * u64::from(METER) / u64::from((*total).max(1));
                    let part = (part as u16).min(METER);
                    self.cells(x, y, part, "█", Token::Signal);
                    self.cells(x + part, y, METER - part, "·", Token::Empty);
                    y += 1;
                }
                Block::Signal { bars, text } => {
                    self.put(x, y, "Signal", t.fg(Token::Muted));
                    self.bars(x + VALUE, y, *bars);
                    self.put(x + VALUE + 5, y, text, t.fg(Token::Text));
                    y += 1;
                }
                Block::Choices { list, at } => y = self.choices(list, *at, y),
                Block::Fields { list, at } => {
                    for (i, (name, text)) in list.iter().enumerate() {
                        let active = i == *at;
                        let field = 44;
                        let shown = crate::app::shorten(text, field - 2);
                        let mut style = t.selected();
                        if !t.has_shades() {
                            style = style.add_modifier(Modifier::UNDERLINED);
                        }
                        let label = if active { Token::Text } else { Token::Muted };
                        self.put(x, y, name, t.fg(label));
                        self.fill(x + VALUE, y, field as u16, 1, style);
                        let after = self.put(x + VALUE + 1, y, &shown, style);
                        if active {
                            let (x, y) = (self.area.x + after, self.area.y + y);
                            cursor = Some(Position::new(x, y));
                            self.put(
                                self.places.text - 2,
                                y - self.area.y,
                                "›",
                                t.bold(Token::Signal),
                            );
                        }
                        y += 1;
                    }
                }
            }
        }
        cursor
    }

    fn paragraph(&mut self, text: &str, mut y: u16, style: Style) -> u16 {
        for line in wrap(text, self.places.width.into()) {
            self.put(self.places.text, y, &line, style);
            y += 1;
        }
        y
    }

    /// A row of blocks, which without colours differ by their shape.
    fn cells(&mut self, x: u16, y: u16, count: u16, plain: &str, token: Token) {
        let glyph = if self.theme.palette == Palette::None {
            plain
        } else {
            "▆"
        };
        self.put(x, y, &glyph.repeat(count.into()), self.theme.fg(token));
    }

    fn choices(&mut self, list: &[Choice], at: usize, mut y: u16) -> u16 {
        let t = self.theme;
        let (x, width) = (self.places.text, self.places.width);
        let gap = u16::from(self.places.wide);
        for (i, choice) in list.iter().enumerate() {
            let lines = || choice.lines.iter().filter(|l| !l.is_empty());
            let height = lines().count().max(1) as u16;
            let (mut name, mut text) = (t.bold(Token::Text), t.fg(Token::Muted));
            if i == at {
                let row = t.selected();
                self.fill(x - 2, y, width + 2, height, row);
                self.put(x - 2, y, "›", t.bold(Token::Signal));
                (name, text) = (row.add_modifier(Modifier::BOLD), row);
            }
            self.put(x, y, &choice.name, name);
            for (line, y) in lines().zip(y..) {
                self.put(x + VALUE, y, line, text);
            }
            y += height + gap;
        }
        y - gap
    }

    fn keys(&mut self, keys: &[(&str, &str)]) {
        let t = self.theme;
        let (mut x, y) = (2, self.places.keys);
        for (key, what) in keys {
            x = self.put(x, y, key, t.bold(Token::Text));
            x = self.put(x + 1, y, what, t.fg(Token::Muted)) + 3;
        }
    }

    fn map(&mut self, rows: &[Row]) {
        let t = self.theme;
        for (i, row) in rows.iter().enumerate() {
            let y = self.places.map + i as u16;
            self.put(2, y, row.name, t.fg(Token::Text));
            let token = match row.word {
                "write" | "done" | "erase" => Token::Signal,
                "failed" => Token::Failed,
                "keep" | "new" | "old" => Token::Info,
                _ => Token::Muted,
            };
            self.put(11, y, row.word, t.fg(token));
            let mut x = 19;
            for cell in &row.cells {
                let (token, plain) = match cell {
                    Cell::Empty => (Token::Empty, "·"),
                    Cell::Kept => (Token::Info, "▓"),
                    Cell::Planned => (Token::Planned, "░"),
                    Cell::Written => (Token::Signal, "█"),
                };
                self.cells(x, y, 1, plain, token);
                x += 2;
            }
        }
    }
}

fn glyph(sign: Sign) -> (&'static str, Token) {
    match sign {
        Sign::Works => ("●", Token::Works),
        Sign::Attention => ("!", Token::Attention),
        Sign::Failed => ("×", Token::Failed),
    }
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

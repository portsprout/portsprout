//! A page of the guide as data, which the browser lays out.
use std::cmp::Ordering;

use crate::json::Json;

/// How sure or how good a value is
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign {
    Ok,
    No,
    Warn,
    Bad,
    Wait,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    /// The name in the answer
    pub name: &'static str,
    pub label: &'static str,
    pub value: String,
    pub hint: String,
    pub error: String,
    pub placeholder: &'static str,
    /// The browser does not show what is typed.
    pub hidden: bool,
}

/// One part of a long task
#[derive(Clone, Debug, PartialEq)]
pub struct Phase {
    pub name: String,
    /// How far it has come
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text(String),
    Note(String),
    /// Something goes on.
    Waiting(String),
    Status(String),
    Problem(String),
    /// What a person should read before the next step
    Warning(String),
    Steps(Vec<String>),
    /// Text to copy
    Code(String),
    Meter {
        label: &'static str,
        done: u32,
        total: u32,
    },
    /// The parts of a task, and the one that goes on
    Phases(Vec<Phase>, usize),
    Fact {
        name: &'static str,
        sign: Option<Sign>,
        value: String,
        note: String,
        /// A button copies the note, or the value if there is none.
        copy: bool,
    },
    Choice {
        name: String,
        text: String,
        note: String,
        chosen: bool,
    },
    Field(Field),
    /// What only some people want to know
    More {
        title: &'static str,
        open: bool,
        body: Vec<Item>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    Main,
    #[default]
    Other,
    Danger,
    /// Next to the others, less visible
    Plain,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Does {
    /// Sends this answer with the values of the page.
    Answer(&'static str),
    /// Sends the text of a file that the user chooses as well.
    File(&'static str),
    Open(String),
    Copy(String),
    /// Ends the guide and shows the board with this address.
    Show(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub id: &'static str,
    /// Of five
    pub step: Option<u32>,
    pub title: String,
    pub text: String,
    pub body: Vec<Item>,
    pub actions: Vec<(String, Kind, Does)>,
    pub more: Vec<Item>,
    /// The drawing, see `web/way.js`.
    pub way: String,
}

fn filled(text: String) -> Json {
    Some(text).filter(|t| !t.is_empty()).into()
}

impl From<Item> for Json {
    fn from(item: Item) -> Self {
        let text = |kind: &str, text: String| vec![("kind", kind.into()), ("text", text.into())];
        Self::Object(match item {
            Item::Text(t) => text("text", t),
            Item::Note(t) => text("note", t),
            Item::Status(t) => text("status", t),
            Item::Problem(t) => text("problem", t),
            Item::Warning(t) => text("warning", t),
            Item::Code(t) => text("code", t),
            Item::Waiting(t) => [text("status", t), vec![("waiting", true.into())]].concat(),
            Item::Steps(list) => vec![("kind", "steps".into()), ("list", list.into())],
            Item::Meter { label, done, total } => vec![
                ("kind", "meter".into()),
                ("label", label.into()),
                ("done", done.into()),
                ("total", total.into()),
            ],
            Item::Phases(list, now) => {
                let state = |i: usize| match i.cmp(&now) {
                    Ordering::Less => "done",
                    Ordering::Equal => "now",
                    Ordering::Greater => "later",
                };
                let phase = |(i, p): (usize, Phase)| {
                    Self::Object(vec![
                        ("name", p.name.into()),
                        ("note", p.note.into()),
                        ("state", state(i).into()),
                    ])
                };
                let list: Vec<_> = list.into_iter().enumerate().map(phase).collect();
                vec![("kind", "phases".into()), ("list", list.into())]
            }
            Item::Fact {
                name,
                sign,
                value,
                note,
                copy,
            } => {
                let sign = sign.map(|s| match s {
                    Sign::Ok => "ok",
                    Sign::No => "no",
                    Sign::Warn => "warn",
                    Sign::Bad => "bad",
                    Sign::Wait => "wait",
                });
                let text = if note.is_empty() { &value } else { &note };
                let copied = copy.then(|| text.clone());
                vec![
                    ("kind", "fact".into()),
                    ("name", name.into()),
                    ("sign", sign.into()),
                    ("copy", copied.into()),
                    ("value", value.into()),
                    ("note", filled(note)),
                ]
            }
            Item::Choice {
                name,
                text,
                note,
                chosen,
            } => vec![
                ("kind", "choice".into()),
                ("name", name.into()),
                ("text", text.into()),
                ("note", filled(note)),
                ("on", chosen.into()),
            ],
            Item::Field(f) => vec![
                ("kind", "field".into()),
                ("name", f.name.into()),
                ("label", f.label.into()),
                ("value", f.value.into()),
                ("hint", filled(f.hint)),
                ("error", filled(f.error)),
                ("placeholder", filled(f.placeholder.into())),
                ("type", if f.hidden { "password" } else { "text" }.into()),
            ],
            Item::More { title, open, body } => vec![
                ("kind", "more".into()),
                ("title", title.into()),
                ("open", open.into()),
                ("body", body.into()),
            ],
        })
    }
}

impl From<Page> for Json {
    fn from(p: Page) -> Self {
        let action = |(label, kind, does): (String, Kind, Does)| {
            let kind = match kind {
                Kind::Main => Some("main"),
                Kind::Danger => Some("danger"),
                Kind::Plain => Some("plain"),
                Kind::Other => None,
            };
            let mut all = vec![("label", label.into()), ("kind", kind.into())];
            all.extend(match does {
                Does::Answer(a) => vec![("answer", a.into())],
                Does::File(a) => vec![("answer", a.into()), ("file", true.into())],
                Does::Open(link) => vec![("link", link.into())],
                Does::Copy(text) => vec![("copy", text.into())],
                Does::Show(address) => vec![("board", address.into())],
            });
            Self::Object(all)
        };
        Self::Object(vec![
            ("id", p.id.into()),
            ("step", p.step.into()),
            ("title", p.title.into()),
            ("text", filled(p.text)),
            ("body", p.body.into()),
            (
                "actions",
                p.actions.into_iter().map(action).collect::<Vec<_>>().into(),
            ),
            ("more", p.more.into()),
            ("way", p.way.into()),
        ])
    }
}

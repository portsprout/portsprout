//! The questions, their consequences and every screen.
//!
//! `BLESS=1 cargo test --test app` writes the expected screens again.
mod board;

use std::fmt::Write;
use std::net::Ipv4Addr;
use std::time::Duration;

use board::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use sprout::app::{App, Block, Effect, Key, Listed, Stage, View};
use sprout::device::{Fault, Port};
use sprout::link::{Link, Report};
use sprout::page::{Does, Kind};
use sprout::secret::Secret;
use sprout::ui::{self, Palette, Theme};
use sprout::wireguard::base64;
use sprout::work::{News, Task};

const URL: &str = "https://login.example.com/a/1f2e3d4c5b6a";

struct Session {
    app: App,
    clock: Duration,
    effects: Vec<Effect>,
}

impl Session {
    fn new() -> Self {
        let (app, effects) = App::new(
            vec![
                release([0x2c, 0x91, 0x5f, 0x7d]),
                wireguard_release([0x8e, 0x40, 0xb3, 0x16]),
            ],
            Some([100, 64, 0, 15].into()),
        );
        assert!(matches!(
            effects[..],
            [Effect::Do(Task::Wait { finished: None })]
        ));
        Self {
            app,
            clock: Duration::ZERO,
            effects,
        }
    }

    /// A session with a board of this flash contents.
    fn with(flash: Vec<u8>) -> Self {
        let mut s = Self::new();
        s.news(News::Ports(vec![port("/dev/example")]));
        assert!(matches!(s.effects[..], [Effect::Do(Task::Open(_))]));
        s.news(News::Opened(Ok(examined(&flash))));
        s
    }

    fn news(&mut self, n: News) -> &mut Self {
        self.effects = self.app.news(n);
        self
    }

    fn key(&mut self, k: Key) -> &mut Self {
        self.effects = self.app.key(k);
        self
    }

    fn enter(&mut self) -> &mut Self {
        self.key(Key::Enter)
    }

    fn esc(&mut self) -> &mut Self {
        self.key(Key::Esc)
    }

    fn down(&mut self) -> &mut Self {
        self.key(Key::Down)
    }

    fn text(&mut self, text: &str) -> &mut Self {
        for c in text.chars() {
            self.key(Key::Char(c));
        }
        self
    }

    fn after(&mut self, seconds: f32) -> &mut Self {
        self.clock += Duration::from_secs_f32(seconds);
        self.app.tick(self.clock);
        self
    }

    fn wifi(&mut self, name: &str) -> &mut Self {
        self.text(name).enter().text("not a secret").enter().enter()
    }

    /// Answers the question for the tunnel with a good file.
    fn tunnel(&mut self) -> &mut Self {
        let file = TextFile::new(&tunnel_file());
        self.key(Key::Clear).text(file.0.to_str().unwrap()).enter()
    }

    /// From a blank board to the review.
    fn review() -> Self {
        let mut s = Self::with(blank_flash());
        s.enter().wifi("example-wifi");
        s
    }

    fn view(&self) -> View {
        self.app.view()
    }

    fn title(&self) -> String {
        self.view().title
    }

    fn words(&self) -> Vec<&'static str> {
        let map = self.view().map.unwrap();
        map.iter().map(|r| r.word).collect()
    }

    fn body(&self) -> String {
        format!("{:?}", self.view().body)
    }
}

fn port(path: &str) -> Port {
    Port {
        path: path.into(),
        serial: None,
    }
}

fn online(signal: i8) -> News {
    News::Heard(Report::Online {
        address: [192, 0, 2, 17],
        signal: Some(signal),
    })
}

/// The same with the address in `tunnel_file`.
fn tunnelled(signal: i8) -> News {
    News::Heard(Report::Online {
        address: [198, 51, 100, 2],
        signal: Some(signal),
    })
}

fn render(view: &View, size: (u16, u16), palette: Palette) -> Buffer {
    themed(
        view,
        size,
        Theme {
            palette,
            light: false,
        },
    )
}

fn themed(view: &View, size: (u16, u16), theme: Theme) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
    t.draw(|f| ui::draw(f, view, theme)).unwrap();
    t.backend().buffer().clone()
}

fn lines(b: &Buffer) -> Vec<String> {
    b.content
        .chunks(b.area.width.into())
        .map(|row| {
            let line: String = row.iter().map(|c| c.symbol()).collect();
            line.trim_end().to_owned()
        })
        .collect()
}

/// Every screen in the order in which a user can meet them.
fn screens() -> Vec<(&'static str, View)> {
    let mut all = Vec::new();
    let mut s = Session::new();
    all.push(("search", s.view()));
    s.after(6.0);
    all.push(("search, after some seconds", s.view()));
    s.news(News::Ports(vec![
        port("/dev/example1"),
        port("/dev/example2"),
    ]));
    all.push(("several boards", s.view()));
    s.enter();
    all.push(("reading", s.view()));
    s.news(News::Opened(Ok(examined(&blank_flash()))));
    all.push(("firmware, blank board", s.view()));
    s.down().down().enter().text("build/portsprout_air");
    all.push(("image file", s.view()));
    s.enter();
    all.push(("image file, wrong", s.view()));
    s.esc().key(Key::Up).key(Key::Up).enter();
    s.text("example-wifi").enter().text("short").enter();
    all.push(("wifi, passphrase too short", s.view()));
    s.text(" but longer").enter();
    all.push(("wifi, manager", s.view()));
    s.enter();
    all.push(("review, blank board", s.view()));

    let mut s = Session::with(installed_flash(0, [1, 2, 3, 4]));
    all.push(("firmware, installed board", s.view()));
    s.enter();
    all.push(("network, keep", s.view()));
    s.down().down();
    all.push(("network, start over", s.view()));
    s.key(Key::Up).key(Key::Up).enter();
    all.push(("backup, installed board", s.view()));
    s.enter();
    all.push(("review, update", s.view()));

    let mut s = Session::with(foreign_flash());
    all.push(("firmware, other program", s.view()));
    s.enter().wifi("example-wifi");
    all.push(("backup, other program", s.view()));
    s.enter().key(Key::Clear).text("board.bin");
    all.push(("backup file", s.view()));
    s.enter().news(News::Saved(1 << 20)).after(6.0);
    all.push(("saving", s.view()));
    s.news(News::BackedUp(Ok(())));
    all.push(("review, other program", s.view()));
    s.enter().news(News::Written(10)).after(9.0);
    all.push(("writing", s.view()));
    s.esc();
    all.push(("stop writing", s.view()));
    s.esc().news(News::Written(20));
    all.push(("writing the startup area", s.view()));
    s.news(News::Written(26)).news(News::Finished(Ok(())));
    all.push(("starting", s.view()));
    s.news(News::Heard(Report::Waiting));
    all.push(("joining", s.view()));
    s.news(News::Heard(Report::WifiDown(15)));
    all.push(("wrong passphrase", s.view()));
    s.news(News::Heard(Report::Connecting));
    all.push(("connecting", s.view()));
    s.news(News::Heard(Report::Login(Link(URL.into()))));
    all.push(("login", s.view()));
    s.news(online(-63));
    all.push(("online", s.view()));
    s.news(online(-78));
    all.push(("online, weak", s.view()));
    s.news(News::Unplugged);
    all.push(("unplugged", s.view()));
    s.key(Key::Char('n'));
    all.push(("next board", s.view()));

    let mut s = Session::review();
    s.enter().news(News::Written(10));
    s.news(News::Finished(Err(Fault::Lost)));
    all.push(("write failed", s.view()));
    s.key(Key::Char('l'));
    all.push(("log", s.view()));

    let mut s = Session {
        app: App::new(Vec::new(), None).0,
        clock: Duration::ZERO,
        effects: Vec::new(),
    };
    s.news(News::Ports(vec![port("/dev/example")]));
    s.news(News::Opened(Ok(examined(&blank_flash())))).down();
    all.push(("firmware, nothing built", s.view()));
    s.enter();
    all.push(("image file for a service", s.view()));

    let mut flash = installed_flash(0, [1, 2, 3, 4]);
    put(&mut flash, NVS, &tailscale_settings());
    let mut s = Session::with(flash);
    s.down();
    all.push(("firmware, other service", s.view()));
    s.enter();
    all.push(("other service, keep", s.view()));
    s.down();
    all.push(("other service, erase", s.view()));
    s.enter().text("tunnel.conf");
    all.push(("tunnel file", s.view()));
    s.enter();
    all.push(("tunnel file, missing", s.view()));
    let file = TextFile::new("[Interface]\nAddress = 198.51.100.2/32\nPrivateKey = x\n");
    s.key(Key::Clear).text(file.0.to_str().unwrap()).enter();
    s.key(Key::Clear).text("tunnel.conf");
    all.push(("tunnel file, next try", s.view()));
    s.tunnel().text("example-wifi").enter().text("not a secret");
    s.enter().text("192.0.2.1").enter();
    all.push(("wifi, manager outside the tunnel", s.view()));
    s.key(Key::Clear).text("198.51.100.1").enter();
    all.push(("backup, other service", s.view()));
    s.enter();
    all.push(("backup file, other service", s.view()));
    s.key(Key::Clear).text("board.bin").enter();
    s.news(News::BackedUp(Ok(())));
    all.push(("review, other service", s.view()));
    s.enter().news(News::Written(13));
    all.push(("erasing the settings", s.view()));
    s.news(News::Finished(Ok(())));
    s.news(News::Heard(Report::Connecting));
    all.push(("connecting to the peer", s.view()));
    s.news(News::Heard(Report::PublicKey([5; 32])));
    all.push(("public key", s.view()));
    s.app.outcome("Copied.");
    all.push(("public key, copied", s.view()));
    s.news(tunnelled(-63));
    all.push(("online, wireguard", s.view()));
    s.news(tunnelled(-78));
    all.push(("online, wireguard, weak", s.view()));
    s.news(News::Heard(Report::Error));
    all.push(("error, wireguard", s.view()));

    let mut s = Session::with(wireguard_flash([1, 2, 3, 4]));
    s.down().enter();
    all.push(("network, wireguard", s.view()));
    s.enter().enter().enter().news(News::Finished(Ok(())));
    s.news(News::Heard(Report::Connecting)).after(11.0);
    s.news(News::Heard(Report::PublicKey([5; 32])));
    all.push(("silent peer", s.view()));
    s.news(News::Heard(Report::Reconnecting));
    s.news(News::Heard(Report::WifiDown(201)));
    s.key(Key::Char('w'));
    all.push(("tunnel file, again", s.view()));
    all
}

/// The screens that are also kept in the large layout.
const LARGE: [&str; 6] = [
    "firmware, installed board",
    "writing",
    "online",
    "other service, erase",
    "review, other service",
    "public key",
];

#[test]
fn every_screen_looks_as_expected() {
    let mut text = String::new();
    for (name, view) in screens() {
        for (size, layout) in [((80, 24), "80x24"), ((100, 30), "100x30")] {
            if size.0 > 80 && !LARGE.contains(&name) {
                continue;
            }
            writeln!(text, "==== {name}, {layout}").unwrap();
            for line in lines(&render(&view, size, Palette::None)) {
                // The file holds nothing that looks like a key.
                let line = line.replace(&base64(&[5; 32]), &format!("{:44}", "<public key>"));
                writeln!(text, "{}", line.trim_end()).unwrap();
            }
        }
    }
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/screens.txt");
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(file, &text).unwrap();
    }
    let want = std::fs::read_to_string(file).unwrap();
    for (n, (got, want)) in text.lines().zip(want.lines()).enumerate() {
        assert_eq!(got, want, "line {} of tests/screens.txt", n + 1);
    }
    assert_eq!(text.lines().count(), want.lines().count());
}

/// Text, keys and map each stay in their part of the window.
#[test]
fn nothing_is_cut_or_painted_over() {
    for (name, view) in screens() {
        for (size, end, keys) in [((80, 24), 17, 22), ((100, 30), 21, 28)] {
            let got = lines(&render(&view, size, Palette::Indexed));
            assert!(got[end - 1].is_empty(), "{name}: {}", got[end - 1]);
            for (key, what) in &view.keys {
                let cap = format!("{key} {what}");
                assert!(got[keys].contains(&cap), "{name}: {cap}");
            }
            let last = view.body.iter().rev().find_map(|b| match b {
                Block::Text(t) | Block::Muted(t) => t.split(' ').next_back(),
                _ => None,
            });
            let shown = got[..end].join("\n");
            assert!(shown.contains(last.unwrap_or("")), "{name}");
        }
    }
}

#[test]
fn a_small_window_says_what_it_needs() {
    for size in [(79, 24), (80, 23), (20, 5), (3, 1), (1, 1)] {
        let b = render(&Session::new().view(), size, Palette::Full);
        let text = lines(&b).join(" ");
        if size.0 > 70 {
            assert!(text.contains("sprout needs 80 x 24."), "{text}");
        }
    }
}

#[test]
fn a_larger_window_keeps_everything_in_its_place() {
    let view = Session::review().view();
    let small = render(&view, (100, 30), Palette::Full);
    let large = render(&view, (160, 50), Palette::Full);
    for y in 2..28 {
        for x in 0..100 {
            assert_eq!(small[(x, y)], large[(x, y)]);
        }
    }
    let (small, large) = (lines(&small), lines(&large));
    assert_eq!(small[28], large[48]);
}

/// The background is that of the terminal, except below selected text, which then
/// has a colour of its own.
#[test]
fn no_text_depends_on_the_guess_of_the_background() {
    for (name, view) in screens() {
        for palette in [Palette::Full, Palette::Indexed, Palette::Named] {
            for light in [false, true] {
                for cell in &themed(&view, (100, 30), Theme { palette, light }).content {
                    let own = cell.bg != Color::Reset;
                    assert!(!own || cell.fg != Color::Reset, "{name}, {palette:?}");
                }
            }
        }
    }
}

#[test]
fn a_colourless_terminal_gets_no_colours() {
    for (name, view) in screens() {
        for size in [(80, 24), (100, 30)] {
            for cell in &render(&view, size, Palette::None).content {
                assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset), "{name}");
            }
        }
    }
    // Selection and map remain visible.
    let view = Session::with(blank_flash()).view();
    let b = render(&view, (80, 24), Palette::None);
    let line = lines(&b).into_iter().find(|l| l.contains('›')).unwrap();
    assert!(line.contains("Tailscale"));
    let field = Session::with(blank_flash()).enter().view();
    let b = render(&field, (80, 24), Palette::None);
    let marked = |c: &ratatui::buffer::Cell| c.modifier.contains(Modifier::UNDERLINED);
    assert!(b.content.iter().any(marked));
}

#[test]
fn the_number_of_colours_follows_the_environment() {
    let detect = |vars: &[(&str, &str)]| {
        Palette::detect(|n| {
            let found = vars.iter().find(|v| v.0 == n);
            found.map(|v| v.1.to_owned())
        })
    };
    let term = ("TERM", "xterm-256color");
    let full = ("COLORTERM", "truecolor");
    assert_eq!(detect(&[term, full]), Palette::Full);
    assert_eq!(detect(&[term]), Palette::Indexed);
    assert_eq!(detect(&[("TERM", "xterm")]), Palette::Named);
    assert_eq!(detect(&[("TERM", "dumb"), full]), Palette::None);
    assert_eq!(detect(&[term, full, ("NO_COLOR", "1")]), Palette::None);
    assert_eq!(detect(&[term, full, ("NO_COLOR", "")]), Palette::Full);
}

#[test]
fn the_steps_show_the_way() {
    let now = |s: &Session| {
        let steps = s.view().steps;
        let at = steps.iter().position(|s| s.stage == Stage::Now).unwrap();
        let done = steps.iter().filter(|s| s.stage == Stage::Done);
        (steps[at].name, done.map(|s| s.name).collect::<Vec<_>>())
    };
    let mut s = Session::new();
    assert_eq!(now(&s), ("Board", vec![]));
    s = Session::with(blank_flash());
    assert_eq!(now(&s), ("VPN", vec!["Board"]));
    s.enter();
    assert_eq!(now(&s), ("Wi-Fi", vec!["Board", "VPN"]));
    s.wifi("example-wifi").enter();
    assert_eq!(now(&s).0, "Install");
    s.news(News::Finished(Ok(())));
    assert_eq!(
        now(&s),
        ("Connect", vec!["Board", "VPN", "Wi-Fi", "Install"])
    );
    // The firmware stays installed while the passphrase is corrected.
    s.news(News::Heard(Report::WifiDown(15)))
        .key(Key::Char('w'));
    assert_eq!(now(&s), ("Wi-Fi", vec!["Board", "VPN", "Install"]));
    s.text("not a secret").enter().enter().news(online(-60));
    assert_eq!(now(&s).0, "Done");
}

/// A picture of the window may be shared.
#[test]
fn privacy_hides_what_identifies_the_user() {
    let name = "example-wifi";
    let mut s = Session::with(blank_flash());
    s.key(Key::Char('p')).enter().text(name).enter();
    // In a field the same key is a letter.
    s.text("password1").enter();
    assert!(!s.body().contains("100.64."));
    s.enter();
    let hidden = |s: &Session| {
        let all = render(&s.view(), (100, 30), Palette::None);
        let all = lines(&all).join("\n");
        assert!(all.contains("Privacy on"));
        for text in [name, "100.64.", "192.0.2", "login.example", "example.com"] {
            assert!(!all.contains(text), "{text} in {all}");
        }
    };
    hidden(&s);
    s.enter().news(News::Finished(Ok(())));
    assert_eq!(network_of(&s).passphrase.bytes(), b"password1");
    for report in [
        Report::Waiting,
        Report::WifiDown(15),
        Report::Connecting,
        Report::Login(Link(URL.into())),
    ] {
        s.news(News::Heard(report));
        hidden(&s);
    }
    // The link still works.
    s.key(Key::Char('o'));
    assert!(matches!(&s.effects[..], [Effect::Browse(l)] if l.0 == URL));
    s.news(online(-60));
    hidden(&s);
    s.key(Key::Char('p'));
    assert!(s.body().contains("192.0.2.17"));

    let mut s = Session::with(wireguard_flash([1; 4]));
    s.key(Key::Char('p')).down().enter();
    hidden(&s);
    s.down().enter().tunnel().wifi(name);
    s.down().enter();
    hidden(&s);
    s.enter().news(News::Finished(Ok(())));
    s.news(News::Heard(Report::Connecting));
    s.news(News::Heard(Report::PublicKey([5; 32])));
    hidden(&s);
    assert!(!s.body().contains(&base64(&[5; 32])) && !s.body().contains("198.51.100"));
}

#[test]
fn a_new_board_is_written_and_gets_its_network() {
    let mut s = Session::review();
    // A blank flash needs no backup, and nothing is written before Enter.
    assert_eq!(s.title(), "Write Tailscale to slot A?");
    assert!(s.effects.is_empty());
    s.enter();
    let [Effect::Do(Task::Write(plan))] = &s.effects[..] else {
        panic!("{:?}", s.effects);
    };
    let steps = plan.steps.len();
    s.news(News::Written(steps)).news(News::Finished(Ok(())));
    let [
        Effect::Do(Task::Start {
            greeting, network, ..
        }),
    ] = &s.effects[..]
    else {
        panic!("{:?}", s.effects);
    };
    let n = network.as_ref().unwrap();
    assert_eq!(
        (*greeting, &n.ssid[..]),
        ("portsprout-air 1", "example-wifi")
    );
    assert_eq!(
        (n.passphrase.bytes(), &n.managers[..]),
        (&b"not a secret"[..], &[Ipv4Addr::new(100, 64, 0, 15)][..])
    );
    assert_eq!(s.words(), ["done", "empty", "done", "empty"]);
    s.news(News::Heard(Report::Waiting));
    assert_eq!(s.words()[1], "new");
    s.news(News::Heard(Report::NeedsLogin));
    s.news(News::Heard(Report::Login(Link(URL.into()))));
    // The board sends the link once. It must stay.
    for report in [Report::NeedsLogin, Report::Waiting, Report::WifiDown(8)] {
        s.news(News::Heard(report));
        assert!(s.body().contains(URL));
    }
    s.key(Key::Char('o'));
    assert!(matches!(&s.effects[..], [Effect::Browse(l)] if l.0 == URL));
    s.key(Key::Char('c'));
    assert!(matches!(&s.effects[..], [Effect::Copy(l)] if l.0 == URL));
    s.app.outcome("The link is copied.");
    assert!(s.body().contains("The link is copied."));
    s.news(online(-70));
    assert!(s.body().contains("−70 dBm, good"));
    s.news(online(-71));
    assert!(s.body().contains("−71 dBm, weak"));
    s.key(Key::Char('n'));
    assert!(matches!(
        &s.effects[..],
        [Effect::Do(Task::Wait { finished: Some(p) })] if p.path == "/dev/example"
    ));
    // Nothing of the first board is left for the next.
    s.news(News::Ports(vec![port("/dev/other")]));
    s.news(News::Opened(Ok(examined(&blank_flash())))).enter();
    let Block::Fields { list, .. } = &s.view().body[0] else {
        panic!()
    };
    assert!(list.iter().all(|f| f.1.is_empty()));
}

#[test]
fn an_update_keeps_the_settings_unless_the_user_starts_over() {
    let mut s = Session::with(installed_flash(1, [1; 4]));
    s.enter().enter().enter().enter();
    assert_eq!(s.words(), ["write", "keep", "write", "old"]);
    s.news(News::Finished(Ok(())));
    assert!(matches!(
        &s.effects[..],
        [Effect::Do(Task::Start { network: None, .. })]
    ));

    // A changed network goes through the firmware and erases nothing.
    let mut s = Session::with(installed_flash(1, [1; 4]));
    s.enter().down().enter().wifi("other-wifi").enter();
    assert_eq!(s.words()[1], "keep");
    s.enter();
    let erased = |s: &Session| match &s.effects[..] {
        [Effect::Do(Task::Write(p))] => p.steps.iter().any(|s| s.data.is_none()),
        other => panic!("{other:?}"),
    };
    assert!(!erased(&s));

    let mut s = Session::with(installed_flash(1, [1; 4]));
    s.enter().down().down();
    assert_eq!(s.words()[1], "erase");
    s.enter().wifi("other-wifi").enter();
    assert!(s.body().contains("All settings on the board are erased."));
    s.enter();
    assert!(erased(&s));
}

#[test]
fn settings_of_other_programs_are_not_erased_silently() {
    let mut flash = foreign_flash();
    put(&mut flash, NVS, &[0x55; 0x6000]);
    let mut s = Session::with(flash);
    s.enter().wifi("example-wifi");
    assert_eq!(s.title(), "The settings on the board are not readable.");
    assert_eq!(s.words()[1], "keep");
    s.enter().down().enter();
    assert_eq!(s.words()[1], "keep");
    s.esc().esc().down().enter().down().enter();
    assert_eq!(s.words()[1], "erase");
}

#[test]
fn escape_goes_back_through_the_answers_and_keeps_them() {
    let mut s = Session::with(foreign_flash());
    s.enter().wifi("example-wifi").down().enter();
    assert_eq!(s.title(), "Write Tailscale to slot A?");
    let mut titles = Vec::new();
    for _ in 0..3 {
        s.esc();
        assert!(s.effects.is_empty());
        titles.push(s.title());
    }
    assert_eq!(
        titles,
        [
            "Save a backup of the flash first?",
            "Which Wi-Fi should the board use?",
            "How do you want to reach the board?"
        ]
    );
    s.enter().enter().enter().enter().enter();
    assert_eq!(s.title(), "Write Tailscale to slot A?");
    assert!(s.body().contains("example-wifi, new"));
    s.esc().esc().esc().esc();
    assert!(s.effects.is_empty());
    s.key(Key::Char('q'));
    assert!(matches!(s.effects[..], [Effect::Quit]));
}

#[test]
fn writing_stops_only_after_a_confirmation() {
    let mut s = Session::review();
    s.enter().news(News::Written(3));
    for key in [Key::Char('s'), Key::Char('q'), Key::Enter] {
        s.key(key);
        assert!(s.effects.is_empty());
    }
    s.key(Key::Interrupt);
    assert!(s.effects.is_empty());
    assert_eq!(s.title(), "Stop writing?");
    s.esc();
    assert_eq!(s.title(), "Writing Tailscale to slot A.");
    s.esc().key(Key::Char('s'));
    assert!(matches!(s.effects[..], [Effect::Stop]));
    // Startup begins after 17 blocks. Then the end is near and stopping harms.
    s.esc().news(News::Written(17));
    assert_eq!(s.title(), "Writing the startup area.");
    s.esc();
    assert_eq!(s.title(), "Writing the startup area.");
    assert_eq!(s.view().keys, [("p", "privacy")]);

    let mut s = Session::review();
    s.enter().news(News::Written(3));
    s.news(News::Finished(Err(Fault::Stopped)));
    assert_eq!(s.title(), "Writing stopped at 192 KB.");
    assert_eq!(s.words()[2], "write");
    s.enter();
    let [Effect::Do(Task::Rewrite { mac, .. })] = &s.effects[..] else {
        panic!("{:?}", s.effects);
    };
    assert_eq!(mac, "00:00:5e:00:53:01");
}

/// Compares the sentences with what really holds at every step.
#[test]
fn a_failed_write_says_what_is_true() {
    for flash in [installed_flash(0, [1; 4]), foreign_flash(), blank_flash()] {
        for erase in [false, true] {
            let installed = flash[SLOTS[0]] == 0xe9 && flash[CHOICE] != 0xe9;
            let mut s = Session::with(flash.clone());
            s.enter();
            if installed && erase {
                s.down().down().enter().wifi("example-wifi").down().enter();
            } else if installed {
                s.enter().enter();
            } else {
                s.wifi("example-wifi");
                if flash[0] == 0xe9 {
                    s.down().enter();
                }
            }
            s.enter();
            fails_at_every_step(&mut s, installed);
        }
    }
    let mut flash = installed_flash(0, [1; 4]);
    put(&mut flash, NVS, &tailscale_settings());
    let mut s = Session::with(flash);
    s.down().enter().down().enter().tunnel();
    s.wifi("example-wifi").down().enter().enter();
    fails_at_every_step(&mut s, true);
}

fn fails_at_every_step(s: &mut Session, installed: bool) {
    let steps = match &s.effects[..] {
        [Effect::Do(Task::Write(p))] => p.steps.clone(),
        other => panic!("{other:?}"),
    };
    for n in 0..steps.len() {
        s.news(News::Written(n));
        s.news(News::Finished(Err(Fault::Lost)));
        let note = s.body();
        // The step after the last confirmed one can have begun.
        let begun = &steps[..=n];
        let touched = |from: usize, to: usize| {
            let hits = |s: &sprout::flash::Step| {
                (s.offset as usize) < to && s.offset as usize + s.size as usize > from
            };
            begun.iter().any(hits)
        };
        let settings = !touched(NVS, NVS + 0x6000);
        assert_eq!(note.contains("Settings are intact."), settings);
        let starts = installed && !touched(0, NVS) && !touched(CHOICE, CHOICE + 0x2000);
        assert_eq!(note.contains("The previous version still starts."), starts);
        assert_eq!(s.words().iter().filter(|w| **w == "failed").count(), 1);
        s.enter();
    }
}

#[test]
fn faults_lead_back_to_a_useful_step() {
    let mut s = Session::new();
    s.news(News::Ports(vec![port("/dev/example")]));
    s.news(News::Opened(Err(Fault::OtherChip("ESP32-S3".into()))));
    assert_eq!(s.title(), "This is an ESP32-S3.");
    assert!(s.body().contains("Nothing on the board was changed."));
    s.enter();
    assert!(matches!(s.effects[..], [Effect::Do(Task::Wait { .. })]));

    // A backup that fails does not lead to writing.
    let mut s = Session::with(foreign_flash());
    s.enter().wifi("example-wifi").enter();
    s.key(Key::Clear).text("board.bin").enter();
    assert!(matches!(
        &s.effects[..],
        [Effect::Do(Task::Backup {
            size: 0x40_0000,
            ..
        })]
    ));
    s.esc();
    assert!(matches!(s.effects[..], [Effect::Stop]));
    s.news(News::BackedUp(Err(Fault::Stopped)));
    assert_eq!(s.title(), "Save a backup of the flash first?");
    s.enter().key(Key::Clear).text("board.bin").enter();
    s.news(News::BackedUp(Err(Fault::File("no space left".into()))));
    assert!(s.body().contains("No space left."));
    s.enter();
    assert_eq!(s.title(), "Where should the backup go?");

    // An existing file is never replaced.
    s.key(Key::Clear).text("Cargo.toml").enter();
    assert!(s.effects.is_empty());
    assert!(s.body().contains("This file exists. Choose another name."));
    s.key(Key::Clear).text("no/such/board.bin").enter();
    assert!(s.body().contains("There is no such folder."));
}

#[test]
fn a_wrong_passphrase_can_be_corrected() {
    let mut s = Session::review();
    s.enter().news(News::Finished(Ok(())));
    s.news(News::Heard(Report::WifiDown(15)));
    // The board says "waiting" between two attempts. The reason stays.
    s.news(News::Heard(Report::Waiting));
    assert_eq!(s.title(), "The board cannot join example-wifi.");
    s.key(Key::Char('w')).text("not a secret").enter().enter();
    let [
        Effect::Do(Task::Start {
            network: Some(n), ..
        }),
    ] = &s.effects[..]
    else {
        panic!("{:?}", s.effects);
    };
    assert_eq!(n.passphrase.bytes(), b"not a secret");
}

/// The last page of the guide in the browser, as text
fn end(s: &Session, reached: Option<bool>) -> String {
    let listed = Listed {
        name: "Living room".into(),
        address: "192.0.2.17".into(),
        reached,
    };
    let page = s.app.page(Some(&listed));
    // The board can be managed only if it answers, and nothing claims more than that.
    let manage = Does::Show(listed.address.clone());
    let has = |does: &Does| page.actions.iter().any(|(_, _, d)| d == does);
    assert_eq!(has(&manage), reached == Some(true));
    let main = page.actions.iter().filter(|(_, k, _)| *k == Kind::Main);
    assert_eq!(main.count(), 1);
    let (title, text, body, way) = (page.title, page.text, page.body, page.way);
    assert_eq!(title == "Living room is connected.", reached == Some(true));
    // The address can be copied as soon as the board has one.
    let online = way.contains("vpn=on");
    let copied = format!("note: {:?}, copy: true", listed.address);
    assert_eq!(format!("{body:?}").contains(&copied), online);
    format!("{title:?} {text:?} {body:?} {way}")
}

#[test]
fn the_page_claims_only_what_is_known() {
    let run = |s: &mut Session, online: fn(i8) -> News| {
        s.enter().news(News::Finished(Ok(())));
        assert_eq!(s.app.unplugged(), None);
        s.news(online(-63));
        assert_eq!(s.app.unplugged(), Some(false));
    };
    let (mut tailscale, mut wireguard) = (Session::review(), Session::with(blank_flash()));
    wireguard.down().enter().tunnel().wifi("example-wifi");
    run(&mut tailscale, online);
    run(&mut wireguard, tunnelled);
    for (s, vpn, help) in [
        (&mut tailscale, "Signed in", "Open Tailscale"),
        (
            &mut wireguard,
            "The server answers",
            "Turn on the WireGuard tunnel",
        ),
    ] {
        let [trying, missing, reached] = [None, Some(false), Some(true)].map(|r| end(s, r));
        for text in [&trying, &missing, &reached] {
            for known in ["Connected to example-wifi", "−63 dBm", vpn] {
                assert!(text.contains(known), "{known}: {text}");
            }
        }
        assert!(trying.contains("Almost there.") && !trying.contains(help));
        assert!(missing.contains("Not reachable yet.") && missing.contains(help));
        assert!(reached.contains("Reaches it") && !reached.contains(help));
        for text in [&trying, &missing] {
            assert!(text.contains("installed and online"));
            assert!(!text.contains("Reaches it") && !text.contains("you=on"));
        }

        s.news(News::Unplugged);
        assert_eq!(s.app.unplugged(), Some(true));
        for text in [None, Some(false)].map(|r| end(s, r)) {
            assert!(text.contains("The cable was removed."));
            for old in ["Connected to", vpn, "dBm", "=on"] {
                assert!(!text.contains(old), "{old}: {text}");
            }
        }
        let text = end(s, Some(true));
        assert!(text.contains("Reaches it") && !text.contains("dBm"));
    }
}

/// The review in the browser, as text
fn review_page(s: &Session) -> String {
    let page = s.app.page(None);
    assert_eq!(page.id, "review");
    format!("{page:?}")
}

#[test]
fn the_page_says_what_is_lost_before_it_is_replaced() {
    let new = Session::review();
    let text = review_page(&new);
    for part in [
        "Ready to install.",
        r#"("Install", Main"#,
        "This computer, or the cable",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("Warning") && !text.contains("Danger"));

    let mut other = Session::with(foreign_flash());
    other.enter().wifi("example-wifi");
    while other.app.page(None).id != "backup" {
        other.enter();
    }
    other.down().enter();
    let text = review_page(&other);
    for part in [
        "Replace what is on the board?",
        "This removes",
        "cannot undo it",
        "Danger",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }

    let mut flash = installed_flash(0, [1; 4]);
    put(&mut flash, NVS, &tailscale_settings());
    let mut same = Session::with(flash.clone());
    same.enter().enter().enter();
    let text = review_page(&same);
    assert!(text.contains("all settings stay as they are") && !text.contains("Warning"));

    let mut change = Session::with(flash);
    change
        .down()
        .enter()
        .down()
        .enter()
        .tunnel()
        .wifi("example-wifi");
    change.down().enter();
    let text = review_page(&change);
    assert!(text.contains("This erases the board’s Tailscale identity") && text.contains("Danger"));
}

#[test]
fn long_input_fits_and_is_bounded() {
    let long = "example-network-with-32-characte";
    let mut s = Session::with(blank_flash());
    s.enter().text(long);
    s.key(Key::Char('x'));
    assert!(s.body().contains("The field is full."));
    s.key(Key::Paste(Secret::new(b"\x1b[2J".to_vec())));
    s.enter();
    s.key(Key::Paste(Secret::new(vec![b'p'; 64])));
    assert!(s.body().contains("The pasted text does not fit."));
    s.key(Key::Paste(Secret::new(b"not a secret\n".to_vec())))
        .enter();
    // This computer is proposed. Another one can follow.
    s.text(", 192.0.2.1").enter();
    assert!(s.body().contains("This is not a tailnet address."));
    s.key(Key::Clear).text("100.64.0").enter();
    assert!(s.body().contains("Enter up to four IPv4 addresses"));
    s.key(Key::Clear).text("100.64.0.15 100.64.0.0").enter();
    assert!(s.body().contains("From 2 computers and over USB"));
    let b = render(&s.view(), (80, 24), Palette::None);
    assert!(
        lines(&b)
            .iter()
            .any(|l| l.ends_with(&format!("{long}, new")))
    );

    let mut s = Session::with(foreign_flash());
    let path = format!("/{}board.bin", "a-long-folder/".repeat(20));
    s.enter().wifi(long).enter().key(Key::Clear).text(&path);
    let b = render(&s.view(), (80, 24), Palette::None);
    assert!(
        lines(&b)
            .iter()
            .any(|l| l.contains("…") && l.contains("/board.bin"))
    );
}

#[test]
fn the_passphrase_never_appears() {
    let mut s = Session::with(foreign_flash());
    s.enter().text("example-wifi").enter().text("not a secret");
    let text = |s: &Session| {
        let b = render(&s.view(), (100, 30), Palette::None);
        lines(&b).join("\n") + &format!("{:?}", s.effects)
    };
    assert!(!text(&s).contains("not a secret"));
    s.enter().enter().down().enter().enter();
    s.news(News::Finished(Ok(())));
    assert!(!text(&s).contains("not a secret"));
}

#[test]
fn the_log_holds_neither_link_nor_address() {
    let mut s = Session::review();
    s.enter().news(News::Finished(Ok(())));
    s.news(News::Heard(Report::Login(Link(URL.into()))));
    s.news(online(-60));
    s.news(News::Heard(Report::Ready {
        greeting: "portsprout-other".into(),
    }));
    s.key(Key::Char('l'));
    let log = s.body();
    assert!(log.contains("Starting the board"));
    assert!(!log.contains("https") && !log.contains("192"), "{log}");
}

/// Everything that a user, a log or a crash report could show.
fn everything(s: &Session) -> String {
    let b = render(&s.view(), (100, 30), Palette::None);
    lines(&b).join("\n") + &format!("{:?} {:?}", s.view(), s.effects)
}

fn network_of(s: &Session) -> &sprout::link::Network {
    match &s.effects[..] {
        [
            Effect::Do(Task::Start {
                network: Some(n), ..
            }),
        ] => n,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_wireguard_board_gets_its_tunnel_and_shows_its_key() {
    let mut s = Session::with(blank_flash());
    s.down().enter().tunnel();
    s.text("example-wifi").enter().text("not a secret").enter();
    // Not a tailnet address, but in AllowedIPs
    s.text("198.51.100.1").enter();
    assert_eq!(s.title(), "Write WireGuard to slot A?");
    s.enter().news(News::Finished(Ok(())));
    let [Effect::Do(Task::Start { greeting, .. })] = &s.effects[..] else {
        panic!("{:?}", s.effects);
    };
    assert_eq!(*greeting, "portsprout-air wireguard 1");
    let n = network_of(&s);
    assert_eq!(n.config.as_ref().unwrap().bytes(), tunnel_config());
    assert_eq!(n.managers, [Ipv4Addr::new(198, 51, 100, 1)]);

    // The key counts once the board has joined the network. Until then a new
    // passphrase makes the board start over with another key.
    let key = News::Heard(Report::PublicKey([5; 32]));
    s.news(News::Heard(Report::Waiting)).news(key);
    assert_eq!(s.title(), "Joining example-wifi.");
    s.news(News::Heard(Report::Connecting));
    s.news(News::Heard(Report::PublicKey([5; 32])));
    let shown = base64(&[5; 32]);
    assert!(s.body().contains(&shown) && s.body().contains("198.51.100.2/32"));
    for report in [Report::Connecting, Report::WifiDown(8), Report::Waiting] {
        s.news(News::Heard(report));
        assert!(s.body().contains(&shown));
    }
    s.key(Key::Char('c'));
    assert!(matches!(&s.effects[..], [Effect::CopyKey(k)] if *k == shown));
    s.app.outcome("Copied.");
    assert!(s.body().contains("Copied.") && s.body().contains(&shown));
    s.news(tunnelled(-63));
    assert_eq!(s.title(), "The board is online.");
}

#[test]
fn the_other_service_gives_up_its_settings_only_with_consent() {
    let mut flash = installed_flash(0, [1; 4]);
    put(&mut flash, NVS, &tailscale_settings());
    let mut s = Session::with(flash);
    s.down().enter();
    assert_eq!(s.title(), "The board is set up for Tailscale.");
    assert_eq!(s.words()[1], "keep");
    // The first choice leads back.
    s.enter();
    assert_eq!(s.title(), "How do you want to reach the board?");
    s.enter().down();
    assert_eq!(s.words()[1], "erase");
    // The network belongs to the other service as well.
    s.enter().tunnel().wifi("example-wifi");
    assert_eq!(s.title(), "Save a backup of the flash first?");
    let Block::Choices { list, at: 0 } = &s.view().body[0] else {
        panic!("{}", s.body());
    };
    assert!(list[0].lines[1].contains("contains keys"));
    s.down().enter();
    assert!(
        s.body()
            .contains("The settings of Tailscale are erased, also its keys.")
    );
    s.enter();
    let [Effect::Do(Task::Write(plan))] = &s.effects[..] else {
        panic!("{:?}", s.effects);
    };
    let erased = plan.steps.iter().filter(|s| s.data.is_none()).count();
    assert_eq!(erased, 1);

    // Going back and choosing the service of the board erases nothing.
    let mut s = Session::with(wireguard_flash([1; 4]));
    s.enter().down().enter();
    assert_eq!(s.title(), "Which Wi-Fi should the board use?");
    s.esc().esc().down().enter().enter().enter();
    assert_eq!(s.title(), "Write WireGuard to slot B?");
    assert_eq!(s.words()[1], "keep");
}

#[test]
fn an_image_has_to_be_of_the_chosen_service() {
    let write = |project: &str| {
        let file = TextFile::new("");
        std::fs::write(&file.0, image(project, [4; 4], 5000)).unwrap();
        file
    };
    let mut s = Session::with(installed_flash(0, [1; 4]));
    let (app, _) = App::new(Vec::new(), None);
    s.app = app;
    s.news(News::Ports(vec![port("/dev/example")]));
    s.news(News::Opened(Ok(examined(&installed_flash(0, [1; 4])))));
    s.down().enter();
    assert_eq!(s.title(), "Which WireGuard image should the board run?");
    let load = |s: &mut Session, project| {
        let file = write(project);
        s.key(Key::Clear).text(file.0.to_str().unwrap()).enter();
    };
    load(&mut s, "portsprout_air");
    assert!(
        s.body()
            .contains("This image is for Tailscale, not for WireGuard.")
    );
    load(&mut s, "portsprout_air_wireguard_qemu");
    assert!(s.body().contains("This image is not a Portsprout service."));
    load(&mut s, "portsprout_air_wireguard");
    assert_eq!(s.title(), "The board is set up for Tailscale.");
    // The entry for any image follows the image.
    s.enter().down().enter();
    assert_eq!(s.title(), "Which image should the board run?");
    load(&mut s, "portsprout_air");
    assert_eq!(s.title(), "Which network should the board use?");
}

#[test]
fn a_wireguard_update_keeps_key_and_tunnel() {
    let mut s = Session::with(wireguard_flash([1; 4]));
    s.down().enter().enter().enter().enter();
    s.news(News::Finished(Ok(())));
    assert!(matches!(
        &s.effects[..],
        [Effect::Do(Task::Start { network: None, .. })]
    ));
    // The peer knows the key already. It only appears if the peer is silent.
    s.news(News::Heard(Report::Connecting));
    s.after(5.0).news(News::Heard(Report::PublicKey([5; 32])));
    assert_eq!(s.title(), "Connecting to the peer.");
    s.after(5.0).news(News::Heard(Report::PublicKey([5; 32])));
    assert_eq!(s.title(), "The peer does not answer yet.");
}

#[test]
fn a_wireguard_board_without_a_tunnel_gets_one() {
    let mut s = Session::with(wireguard_flash([1; 4]));
    s.down().enter().enter().enter().enter();
    s.news(News::Finished(Ok(())));
    s.news(News::Heard(Report::NeedsConfiguration));
    assert!(s.body().contains("The board has no tunnel yet."));
    s.tunnel().wifi("example-wifi");
    let n = network_of(&s);
    assert_eq!(n.config.as_ref().unwrap().bytes(), tunnel_config());
    // The same after a wrong passphrase
    s.news(News::Heard(Report::WifiDown(15)));
    s.key(Key::Char('w'));
    assert_eq!(s.title(), "Which tunnel should the board use?");
    s.tunnel().text("not a secret").enter().enter();
    assert!(network_of(&s).config.is_some());
}

#[test]
fn a_network_without_a_tunnel_is_not_offered() {
    let mut flash = wireguard_flash([1; 4]);
    put(
        &mut flash,
        NVS,
        &settings(b"example-wifi", b"not a secret", 0),
    );
    let mut s = Session::with(flash);
    s.down().enter();
    assert_eq!(s.title(), "Which tunnel should the board use?");
    s.tunnel().wifi("other-wifi").enter();
    assert!(s.body().contains("The board replaces its network"));
    assert_eq!(s.words()[1], "keep");
}

#[test]
fn the_preshared_key_never_appears() {
    let secret = base64(&PRESHARED);
    let bytes = "9, 9, 9";
    let mut s = Session::with(blank_flash());
    let clean = |s: &Session| {
        let all = everything(s);
        assert!(
            !all.contains(&secret[..12]) && !all.contains(bytes),
            "{all}"
        );
    };
    s.down().enter();
    // A file with an error in the line of the key
    let file = TextFile::new(&tunnel_file().replace(&secret, &secret[1..]));
    s.key(Key::Clear).text(file.0.to_str().unwrap()).enter();
    assert!(s.body().contains("Line 6: PresharedKey is not"));
    clean(&s);
    s.tunnel();
    clean(&s);
    s.wifi("example-wifi").enter().news(News::Finished(Ok(())));
    clean(&s);
    s.news(News::Heard(Report::Connecting));
    s.news(News::Heard(Report::PublicKey([5; 32])));
    clean(&s);
    s.news(News::Heard(Report::Reconnecting));
    s.news(News::Heard(Report::Failed)).key(Key::Char('l'));
    assert_eq!(s.title(), "Log");
    clean(&s);
    // The public key is no secret, but it identifies the board.
    assert!(!s.body().contains(&base64(&[5; 32])[..12]));
}

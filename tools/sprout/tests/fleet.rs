//! The list of boards: its file, its updates and its screens.
mod board;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use board::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use sprout::app::Key;
use sprout::fleet::{Effect, Fleet, News};
use sprout::link::Report;
use sprout::remote::{Info, Trouble};
use sprout::store::{self, Device, Store};
use sprout::ui::{self, Palette, Theme};

const HOME: &str = "100.64.0.15";
const CABIN: &str = "192.0.2.17";
const OLD: &str = "01020304";
const NEW: [u8; 4] = [0x2c, 0x91, 0x5f, 0x7d];

fn device(name: &str, address: &str) -> Device {
    Device {
        name: name.into(),
        address: address.into(),
        project: "portsprout_air".into(),
        build: OLD.into(),
        seen: 1,
        networks: vec!["Example Home".into()],
    }
}

fn info(build: &str) -> (String, Info) {
    let info = Info {
        report: Report::Online {
            address: [100, 64, 0, 15],
            signal: Some(-52),
        },
        free: 150_000,
        lowest: 80_000,
        signal: -52,
        uptime: Duration::from_secs(7320),
        build: build.into(),
    };
    ("portsprout_air".into(), info)
}

/// Two boards that answer and run an old build.
fn fleet() -> Fleet {
    let list = vec![device("Home", HOME), device("Cabin", CABIN)];
    let (mut fleet, effects) = Fleet::new(list, vec![release(NEW)], false);
    assert!(matches!(&effects[..], [Effect::Ask(a), Effect::Ask(b)] if a == HOME && b == CABIN));
    for address in [HOME, CABIN] {
        fleet.news(News::Answer(address.into(), Ok(info(OLD))));
    }
    fleet
}

fn states(fleet: &Fleet) -> Vec<String> {
    fleet.view().lines.into_iter().map(|l| l.state).collect()
}

fn screen(fleet: &Fleet, size: (u16, u16)) -> String {
    let theme = Theme {
        palette: Palette::None,
        light: false,
    };
    let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
    terminal
        .draw(|f| ui::draw_fleet(f, &fleet.view(), theme))
        .unwrap();
    let cells = terminal.backend().buffer().content();
    let lines = cells.chunks(size.0.into()).map(|row| {
        let line: String = row.iter().map(|c| c.symbol()).collect();
        line.trim_end().to_owned() + "\n"
    });
    lines.collect()
}

/// A file in a folder that no other test uses.
fn file(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("sprout-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder.join("portsprout/devices")
}

#[test]
fn the_file_keeps_the_boards() {
    let path = file("keeps");
    let store = Store::at(path.clone());
    assert_eq!(store.list().unwrap(), []);
    store
        .change(|all| {
            store::remember(all, HOME, "portsprout_air", OLD);
            store::remember(all, CABIN, "portsprout_air_wireguard", OLD);
            store::add_network(all, CABIN, "Example\tCabin");
            store::add_network(all, CABIN, "");
            store::rename(all, HOME, " Home ").unwrap();
        })
        .unwrap();
    let list = store.list().unwrap();
    let names: Vec<_> = list.iter().map(|d| &d.name[..]).collect();
    assert_eq!(names, ["Home", "Portsprout Air 2"]);
    assert_eq!(list[1].networks, ["Example?Cabin"]);
    assert_eq!(store::find(&list, "hOME").unwrap().address, HOME);
    assert_eq!(store::find(&list, CABIN), Some(&list[1]));
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // An answer keeps the name and the networks.
    store
        .change(|all| store::remember(all, CABIN, "portsprout_air", "05060708"))
        .unwrap();
    let after = store.list().unwrap();
    assert_eq!(after[1].name, list[1].name);
    assert_eq!(after[1].networks, list[1].networks);
    assert_eq!(after[1].build, "05060708");
    fs::remove_dir_all(path.ancestors().nth(2).unwrap()).unwrap();
}

#[test]
fn a_damaged_file_is_not_overwritten() {
    let path = file("damaged");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Home\n").unwrap();
    let store = Store::at(path.clone());
    assert!(store.change(|all| all.clear()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "Home\n");
    fs::remove_dir_all(path.ancestors().nth(2).unwrap()).unwrap();
}

#[test]
fn names_are_unique_and_short() {
    let mut list = vec![device("Home", HOME), device("Cabin", CABIN)];
    for bad in ["", "  ", "-x", "#x", "a\tb", "cabin", &"x".repeat(25)] {
        assert!(store::rename(&mut list, HOME, bad).is_err(), "{bad}");
    }
    store::rename(&mut list, HOME, "HOME").unwrap();
    assert_eq!(list[0].name, "HOME");

    // The guide does not ask again when another board has the name.
    let long = "x".repeat(24);
    for (name, given) in [
        (" Office ", "Office"),
        ("home", "home"),
        ("cabin", "cabin 2"),
        (&long, &long),
    ] {
        store::call(&mut list, HOME, name);
        assert_eq!(list[0].name, given);
    }
    store::call(&mut list, CABIN, &long);
    assert_eq!(list[1].name, format!("{} 2", "x".repeat(22)));
}

#[test]
fn all_boards_are_updated_one_after_the_other() {
    let mut f = fleet();
    assert_eq!(states(&f), ["Update ready"; 2]);
    assert!(f.key(Key::Char('a')).is_empty());
    let effects = f.key(Key::Enter);
    assert!(matches!(&effects[..], [Effect::Update(a, r)] if a == HOME && r.build == "2c915f7d"));
    let half = News::Sent {
        address: HOME.into(),
        sent: 50,
        total: 100,
    };
    f.news(half);
    assert_eq!(states(&f), ["Sending 50 %", "Update ready"]);

    // Neither a second update nor the end in the middle of one, except by Control-C
    assert!(f.key(Key::Char('u')).is_empty() && f.key(Key::Enter).is_empty());
    assert!(f.key(Key::Char('q')).is_empty());
    assert!(matches!(f.key(Key::Interrupt)[..], [Effect::Quit]));
    // The board is busy and is not asked.
    let asked = f.tick(Duration::from_secs(31));
    assert!(matches!(&asked[..], [Effect::Ask(a)] if a == CABIN));

    let effects = f.news(News::Updated(HOME.into(), Ok(())));
    assert!(
        matches!(&effects[..], [Effect::Ask(a), Effect::Update(b, _)] if a == HOME && b == CABIN)
    );
    f.news(News::Answer(HOME.into(), Ok(info("2c915f7d"))));
    f.news(News::Updated(CABIN.into(), Ok(())));
    f.news(News::Answer(CABIN.into(), Ok(info("2c915f7d"))));
    assert_eq!(states(&f), ["Online"; 2]);
    assert!(matches!(f.key(Key::Char('q'))[..], [Effect::Quit]));
}

#[test]
fn a_failed_update_ends_the_series() {
    let mut f = fleet();
    f.key(Key::Char('a'));
    f.key(Key::Enter);
    let effects = f.news(News::Updated(HOME.into(), Err(Trouble::Returned)));
    assert!(matches!(&effects[..], [Effect::Ask(a)] if a == HOME));
    assert_eq!(states(&f), ["Update failed", "Update ready"]);
    let text = screen(&f, (80, 24));
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(text.contains("Home: The board has restarted with its previous version."));
    assert!(text.contains("The other boards were not updated."));
}

#[test]
fn a_board_is_updated_only_if_that_is_possible() {
    let mut f = fleet();
    f.news(News::Answer(HOME.into(), Err(Trouble::NotAllowed)));
    f.news(News::Answer(CABIN.into(), Ok(info("2c915f7d"))));
    assert_eq!(states(&f), ["No answer", "Online"]);
    for key in ['u', 'a'] {
        f.key(Key::Char(key));
        assert!(f.key(Key::Enter).is_empty());
    }
    // An unknown program, and one without an image on this computer
    for project in ["other", "portsprout_air_wireguard"] {
        let (_, i) = info(OLD);
        f.news(News::Answer(HOME.into(), Ok((project.into(), i))));
        assert_eq!(states(&f), ["Online"; 2]);
    }
}

#[test]
fn boards_are_added_named_and_forgotten() {
    let mut f = fleet();
    let write = |f: &mut Fleet, text: &str| {
        f.key(Key::Clear);
        text.chars().for_each(|c| drop(f.key(Key::Char(c))));
        f.key(Key::Enter)
    };
    f.key(Key::Char('n'));
    assert!(write(&mut f, "Cabin").is_empty());
    assert!(screen(&f, (80, 24)).contains("Another board has this name."));
    let effects = write(&mut f, "Office");
    assert!(matches!(&effects[..], [Effect::Rename(a, n)] if a == HOME && n == "Office"));

    f.key(Key::Char('+'));
    let effects = write(&mut f, "192.0.2.18");
    assert!(matches!(&effects[..], [Effect::Add(a)] if a == "192.0.2.18"));
    let mut list = vec![device("Office", HOME), device("Cabin", CABIN)];
    list.push(device("Portsprout Air", "192.0.2.18"));
    f.stored(list.clone());
    f.news(News::Added(Ok("192.0.2.18".into())));
    assert_eq!(f.view().at, 2);

    f.key(Key::Char('f'));
    let effects = f.key(Key::Enter);
    assert!(matches!(&effects[..], [Effect::Forget(a)] if a == "192.0.2.18"));
    list.pop();
    f.stored(list);
    assert_eq!(f.view().at, 1);
    // What the others have answered is still known.
    assert_eq!(states(&f), ["Update ready"; 2]);
}

#[test]
fn privacy_hides_what_identifies_a_board() {
    let mut f = fleet();
    f.key(Key::Char('p'));
    let text = screen(&f, (80, 24));
    for hidden in ["Home", "Cabin", HOME, CABIN] {
        assert!(!text.contains(hidden), "{hidden}");
    }
    assert!(text.contains("Board 1") && text.contains("Privacy on"));
}

#[test]
fn a_long_list_moves_with_the_selection() {
    let list: Vec<_> = (1..=12)
        .map(|n| device(&format!("Board {n}."), &format!("192.0.2.{n}")))
        .collect();
    let (mut f, _) = Fleet::new(list, Vec::new(), false);
    assert!(screen(&f, (80, 24)).contains("1 to 5 of 12"));
    for _ in 0..20 {
        f.key(Key::Down);
    }
    let text = screen(&f, (80, 24));
    assert!(text.contains("› Board 12.") && text.contains("8 to 12 of 12"));
    assert!(!text.contains("Board 7."));
}

/// The longest texts fit into the smallest window.
#[test]
fn screens() {
    let mut f = fleet();
    let want = "
   P   Portsprout   on your network                                Privacy off

    2 boards, 2 updates are ready

  › Home                      Tailscale  ▂▄▆█ −52 dBm    ↑ Update ready
    Cabin                     Tailscale  ▂▄▆█ −52 dBm    ↑ Update ready

    Home
    Address      100.64.0.15
    Networks     Example Home
    Software     Build 01020304. This computer has 2c915f7d.
    Running for  2 h 2 min
    Memory       146 KB free, 78 KB at the lowest








  ↑↓ move   u update   a all   n name   + add   f forget   p privacy   q quit

";
    assert_eq!(screen(&f, (80, 24)), want);
    for key in ['u', 'a', 'n', '+', 'f'] {
        f.key(Key::Char(key));
        let view = f.view();
        let text = screen(&f, (80, 24));
        for (key, what) in &view.keys {
            assert!(text.contains(&format!("{key} {what}")), "{key} {what}");
        }
        f.key(Key::Esc);
    }
    let long = News::Updated(
        HOME.into(),
        Err(Trouble::NoAnswer(std::io::ErrorKind::TimedOut)),
    );
    f.news(long);
    f.news(News::Answer(HOME.into(), Ok(info(OLD))));
    let text = screen(&f, (80, 24));
    assert!(
        text.contains("may be busy.") && text.contains("Memory"),
        "{text}"
    );
}

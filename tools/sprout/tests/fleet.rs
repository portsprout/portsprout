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
use sprout::flash::Release;
use sprout::fleet::{Effect, FILE, Fleet, LOCAL, News, Source};
use sprout::link::Report;
use sprout::releases::{Catalog, Published};
use sprout::remote::{Info, KeyExchange, Trouble, Tunnel, explain};
use sprout::service;
use sprout::store::{self, Device, Store};
use sprout::ui::{self, Palette, Theme};
use sprout::version::{Agreed, Build, is_local, name};

const HOME: &str = "100.64.0.15";
const CABIN: &str = "192.0.2.17";
const OLD: &str = "01020304";
const NEW: [u8; 4] = [0x2c, 0x91, 0x5f, 0x7d];
const AIR: &str = "portsprout_air";

fn device(name: &str, address: &str) -> Device {
    Device {
        name: name.into(),
        address: address.into(),
        project: "portsprout_air".into(),
        version: "0.1.0".into(),
        build: OLD.into(),
        seen: 1,
        networks: vec!["Example Home".into()],
    }
}

const HYBRID: Tunnel = Tunnel {
    session: Some(KeyExchange::Hybrid),
    policy: Some(KeyExchange::Hybrid),
};

/// An answer without a version if it is empty
fn info(version: &str, build: &str) -> (String, Info) {
    let known = !version.is_empty();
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
        version: version.into(),
        security: known.then_some(1),
        options: known.then_some(0),
        tunnel: if known { HYBRID } else { Tunnel::default() },
    };
    (AIR.into(), info)
}

/// Two boards that answer and run an older release than the one on this computer.
fn fleet() -> Fleet {
    let list = vec![device("Home", HOME), device("Cabin", CABIN)];
    let image = release_of(AIR, "0.2.0", NEW);
    let release = as_published(&image);
    let (mut fleet, effects) = Fleet::new(list, vec![image], false);
    assert!(matches!(&effects[..], [Effect::Ask(a), Effect::Ask(b)] if a == HOME && b == CABIN));
    fleet.news(News::Releases(release));
    for address in [HOME, CABIN] {
        fleet.news(News::Answer(address.into(), Ok(info("0.1.0", OLD))));
    }
    fleet
}

fn runs(project: &str, version: &str, id: &str) -> Build {
    Build {
        project: project.into(),
        version: version.into(),
        id: id.into(),
        ..Build::default()
    }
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
            store::remember(all, HOME, &runs(AIR, "0.1.0-dev", OLD));
            store::remember(all, CABIN, &runs(WIREGUARD, "", OLD));
            store::add_network(all, CABIN, "Example\tCabin");
            store::add_network(all, CABIN, "");
            store::rename(all, HOME, " Home ").unwrap();
        })
        .unwrap();
    let list = store.list().unwrap();
    let names: Vec<_> = list.iter().map(|d| &d.name[..]).collect();
    assert_eq!(names, ["Home", "Portsprout Air 2"]);
    assert_eq!(list[1].networks, ["Example?Cabin"]);
    let kept = |d: &Device| (d.version.clone(), d.build.clone());
    assert_eq!(kept(&list[0]), ("0.1.0-dev".into(), OLD.into()));
    assert_eq!(kept(&list[1]), (String::new(), OLD.into()));
    assert_eq!(store::find(&list, "hOME").unwrap().address, HOME);
    assert_eq!(store::find(&list, CABIN), Some(&list[1]));
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // An answer keeps the name and the networks.
    store
        .change(|all| store::remember(all, CABIN, &runs(AIR, "", "05060708")))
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
    assert!(
        matches!(&effects[..], [Effect::Update(a, r)] if a == HOME && r.about().id == "2c915f7d")
    );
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
    assert!(matches!(&asked[..], [Effect::Ask(a), Effect::Look(false)] if a == CABIN));

    let effects = f.news(News::Updated(HOME.into(), Ok(())));
    assert!(
        matches!(&effects[..], [Effect::Ask(a), Effect::Update(b, _)] if a == HOME && b == CABIN)
    );
    f.news(News::Answer(HOME.into(), Ok(info("0.2.0", "2c915f7d"))));
    f.news(News::Updated(CABIN.into(), Ok(())));
    f.news(News::Answer(CABIN.into(), Ok(info("0.2.0", "2c915f7d"))));
    assert_eq!(states(&f), ["Online"; 2]);
    assert!(matches!(f.key(Key::Char('q'))[..], [Effect::Quit]));
}

#[test]
fn a_failed_update_ends_the_series() {
    let mut f = fleet();
    f.key(Key::Char('a'));
    f.key(Key::Enter);
    let effects = f.news(News::Updated(HOME.into(), Err(explain(Trouble::Returned))));
    assert!(matches!(&effects[..], [Effect::Ask(a)] if a == HOME));
    assert_eq!(states(&f), ["Update failed", "Update ready"]);
    let text = screen(&f, (80, 24));
    let text = squeezed(&text);
    assert!(text.contains("Home: The board has restarted with its previous version."));
    assert!(text.contains("The other boards were not updated."));
}

#[test]
fn a_board_is_updated_only_if_that_is_possible() {
    let mut f = fleet();
    f.news(News::Answer(HOME.into(), Err(Trouble::NotAllowed)));
    f.news(News::Answer(CABIN.into(), Ok(info("0.2.0", "2c915f7d"))));
    assert_eq!(states(&f), ["No answer", "Online"]);
    for key in ['u', 'a'] {
        f.key(Key::Char(key));
        assert!(f.key(Key::Enter).is_empty());
    }
    // An unknown program, and one without an image on this computer
    for project in ["other", "portsprout_air_wireguard"] {
        let (_, i) = info("0.1.0", OLD);
        f.news(News::Answer(HOME.into(), Ok((project.into(), i))));
        assert_eq!(states(&f), ["Online"; 2]);
    }
}

/// A board that runs this, and this image on the computer
fn relation(board: (&str, &str, u32, u32), image: (&str, u32, u32)) -> Fleet {
    let (version, build, security, options) = board;
    let mut answer = info(version, build);
    if !version.is_empty() {
        (answer.1.security, answer.1.options) = (Some(security), Some(options));
    }
    let mut bytes = image_bytes(NEW);
    if !image.0.is_empty() {
        bytes = versioned(bytes, image.0, image.1, image.2);
    }
    let local = Release::new(&bytes, None).unwrap();
    let release = as_published(&local);
    let (mut f, _) = Fleet::new(vec![device("Home", HOME)], vec![local], false);
    f.news(News::Releases(release));
    f.news(News::Answer(HOME.into(), Ok(answer)));
    f
}

/// The releases if this image is the only one, or none if it has no version of a release.
fn as_published(image: &Release) -> Catalog {
    let about = Build::from(image);
    let release = semver::Version::parse(&about.version).is_ok_and(|v| !is_local(&v));
    let (Some(security), Some(options), true) = (about.security, about.options, release) else {
        return Catalog::default();
    };
    let entry = Published {
        build: about.id,
        options,
        ..published(&about.version, &about.project, security)
    };
    Catalog {
        images: vec![entry],
        ..Catalog::default()
    }
}

fn image_bytes(build: [u8; 4]) -> Vec<u8> {
    image(AIR, build, 80_000)
}

fn installs(f: &mut Fleet, id: &str, agreed: Agreed) -> Result<(), String> {
    let effects = f.install(HOME, id, agreed)?;
    assert!(matches!(&effects[..], [Effect::Update(a, _)] if a == HOME));
    Ok(())
}

const BOTH: Agreed = Agreed {
    older: true,
    loss: true,
};

/// Only a higher version is an update. Everything else needs a decision, and what the
/// board would refuse is not sent.
#[test]
fn another_build_is_not_an_update() {
    const NONE: Agreed = Agreed {
        older: false,
        loss: false,
    };
    const OLDER: Agreed = Agreed {
        older: true,
        ..NONE
    };
    const LOSS: Agreed = Agreed { loss: true, ..NONE };
    // The board, the image, the word for it, an update, and what has to be agreed to
    #[rustfmt::skip]
    let cases = [
        (("0.1.0", OLD, 1, 0), ("0.2.0", 1, 0), "Newer", true, Some(NONE)),
        (("0.2.0-rc.1", OLD, 1, 0), ("0.2.0", 1, 0), "Newer", true, Some(NONE)),
        // Neither a build from a working tree nor a pre-release is offered by itself.
        (("0.1.0", OLD, 1, 0), ("0.2.0-dev", 1, 0), "Newer", false, Some(NONE)),
        (("0.1.0", OLD, 1, 0), ("0.2.0-rc.1", 1, 0), "Newer", false, Some(NONE)),
        (("0.1.0-dev", OLD, 1, 0), ("0.1.0-dev", 1, 0), "Different build", false, Some(NONE)),
        (("0.2.0", OLD, 1, 0), ("0.2.0+1", 1, 0), "Different build", false, Some(NONE)),
        (("0.10.0", OLD, 1, 0), ("0.9.0", 1, 0), "Older", false, Some(OLDER)),
        (("0.2.0", OLD, 1, 0), ("0.2.0-dev", 1, 0), "Older", false, Some(OLDER)),
        // No version on one side or on both, and a text that is none
        (("", OLD, 0, 0), ("0.2.0", 1, 0), "Age unknown", false, Some(LOSS)),
        (("", OLD, 0, 0), ("", 0, 0), "Age unknown", false, Some(LOSS)),
        (("8d5d1cb-dirty", OLD, 1, 0), ("0.2.0", 1, 0), "Age unknown", false, Some(NONE)),
        // The security version decides, whatever the version says.
        (("0.1.0", OLD, 2, 0), ("0.2.0", 1, 0), "Not possible", false, None),
        (("0.1.0", OLD, 1, 0), ("", 0, 0), "Not possible", false, None),
        (("0.1.0", "2c915f7d", 1, 0), ("0.1.0", 1, 0), "On the board", false, None),
        // What was built in on the board and is missing in the image, also a later option
        (("0.1.0", OLD, 1, 1), ("0.2.0", 1, 0), "Newer", true, Some(LOSS)),
        // The same option on both sides can stand for another route, and a new one opens access.
        (("0.1.0", OLD, 1, 1), ("0.2.0", 1, 1), "Newer", true, Some(LOSS)),
        (("0.1.0", OLD, 1, 2), ("0.2.0", 1, 2), "Newer", true, Some(LOSS)),
        (("0.1.0", OLD, 1, 0), ("0.2.0", 1, 1), "Newer", true, Some(LOSS)),
        (("0.1.0", OLD, 1, 4), ("0.2.0", 1, 4), "Newer", true, Some(NONE)),
        (("0.1.0", OLD, 1, 8), ("0.2.0", 1, 8), "Newer", true, Some(NONE)),
        (("0.1.0", OLD, 1, 1 << 31), ("0.2.0", 1, 1 << 31), "Newer", true, Some(LOSS)),
        (("0.1.0", OLD, 1, 8), ("0.2.0", 1, 1), "Newer", true, Some(LOSS)),
        (("0.1.0", OLD, 1, 1 << 31), ("0.2.0", 1, 0), "Newer", true, Some(LOSS)),
        (("0.2.0", OLD, 1, 5), ("0.1.0", 1, 1), "Older", false, Some(BOTH)),
    ];
    for (board, image, word, update, asks) in cases {
        let case = format!("{board:?} {image:?}");
        let mut f = relation(board, image);
        let card = f.cards().next().unwrap();
        assert_eq!(card.choices[0].change.word(), word, "{case}");
        assert_eq!(card.update.is_some(), update, "{case}");
        assert_eq!(states(&f) == ["Update ready"], update, "{case}");
        // All boards together get only what needs no further question.
        let plain = update && asks == Some(NONE);
        assert_eq!(f.all_ready().len(), usize::from(plain), "{case}");
        for (agreed, enough) in [
            (NONE, asks == Some(NONE)),
            (OLDER, asks.is_some_and(|a| !a.loss)),
            (LOSS, asks.is_some_and(|a| !a.older)),
            (BOTH, asks.is_some()),
        ] {
            let mut f = relation(board, image);
            assert_eq!(
                installs(&mut f, LOCAL, agreed).is_ok(),
                enough,
                "{case} {agreed:?}"
            );
        }
        assert!(f.update_all().is_empty() || plain, "{case}");
    }
}

#[test]
fn a_file_is_subject_to_the_same_rules() {
    let mut f = relation(("0.2.0", OLD, 2, 1), ("0.2.0", 2, 1));
    let file = |bytes: &[u8]| Release::new(bytes, None).unwrap();
    let older = versioned(image_bytes([7; 4]), "0.1.0", 2, 0);
    let withdrawn = versioned(image_bytes([7; 4]), "0.3.0", 1, 1);
    let running = image_bytes([1, 2, 3, 4]);
    let other = image(WIREGUARD, [7; 4], 80_000);
    for (bytes, why) in [
        (&withdrawn, "security"),
        (&running, "already runs"),
        (
            &other,
            "The board runs Tailscale and the image is WireGuard.",
        ),
    ] {
        let refused = f.offer(HOME, file(bytes)).unwrap_err();
        assert!(refused.contains(why), "{refused}");
    }
    assert!(installs(&mut f, FILE, BOTH).is_err());
    f.offer(HOME, file(&older)).unwrap();
    let why = installs(&mut f, FILE, Agreed::default()).unwrap_err();
    assert!(why.contains("older") && why.contains("takes away the route to a LAN host"));
    // The file is for this board only, and nobody asks for an update to it.
    assert!(f.install(CABIN, FILE, BOTH).is_err() && f.all_ready().is_empty());
    installs(&mut f, FILE, BOTH).unwrap();
}

/// The boards that get an update together, as the page finds them
fn together(f: &Fleet) -> Vec<String> {
    let plain = f
        .cards()
        .filter(|c| c.update.is_some() && c.left_out.is_none());
    plain.map(|c| c.device.address.clone()).collect()
}

/// Whether a board is named as left out, and whether it gets nothing, is the same.
#[test]
fn a_board_is_updated_or_left_out() {
    let list = vec![device("Cabin", CABIN)];
    let (mut f, _) = Fleet::new(list, vec![release_of(AIR, "0.3.0", NEW)], false);
    f.news(News::Answer(CABIN.into(), Ok(info("0.1.0", OLD))));
    let mut check = |all: &[&str], out| {
        assert_eq!(f.all_ready(), all);
        assert_eq!(together(&f), all);
        assert_eq!(f.cards().next().unwrap().left_out.is_some(), out);
        f.news(News::Releases(as_published(&release_of(AIR, "0.3.0", NEW))));
    };
    // The image says that it is a release, and nothing else does.
    check(&[], true);
    check(&[CABIN], false);
}

/// Boards of every kind, and what one key does with them
#[test]
fn a_mixed_fleet_is_updated_only_where_it_is_right() {
    let names = [
        "Old", "Same", "New", "Early", "Later", "Other", "Silent", "Route", "Last",
    ];
    let at = |i: usize| format!("192.0.2.{}", i + 1);
    let list = names
        .iter()
        .enumerate()
        .map(|(i, n)| device(n, &at(i)))
        .collect();
    let image = release_of(AIR, "0.2.0", NEW);
    let release = as_published(&image);
    let (mut f, _) = Fleet::new(list, vec![image], false);
    for (i, version, id) in [
        (0, "0.1.0", OLD),
        (1, "0.2.0", OLD),
        (2, "0.2.0", "2c915f7d"),
        (3, "", OLD),
        (4, "0.3.0", OLD),
        (5, "0.1.0", OLD),
        (7, "0.1.0", OLD),
        (8, "0.1.0", OLD),
    ] {
        let mut answer = info(version, id);
        match i {
            5 => answer.0 = WIREGUARD.into(),
            7 => answer.1.options = Some(1),
            _ => {}
        }
        f.news(News::Answer(at(i), Ok(answer)));
    }
    f.news(News::Answer(at(6), Err(Trouble::NotAllowed)));
    let mut want = ["Online"; 9];
    for i in [0, 7, 8] {
        want[i] = "Update ready";
    }
    want[6] = "No answer";
    assert_eq!(states(&f), want);
    // Until the image is known as a release, only its own word says that it is one.
    assert!(f.all_ready().is_empty());
    let why = f.cards().next().unwrap().left_out.unwrap();
    assert!(why.contains("is not among the releases"), "{why}");
    f.news(News::Releases(release));
    assert_eq!(states(&f), want);
    // The one with a route has an update, but not without a question.
    assert_eq!(f.all_ready(), [at(0), at(8)]);
    assert_eq!(together(&f), f.all_ready());
    let out: Vec<_> = f.cards().map(|c| c.left_out).collect();
    let left: Vec<_> = (0..9).filter(|&i| out[i].is_some()).collect();
    assert_eq!(left, [3, 7]);

    f.key(Key::Char('a'));
    let text = squeezed(&screen(&f, (80, 30)));
    for part in [
        "Update 2 boards?",
        "Early is left out. The board or the image has no version",
        "does not say with which options it was built.",
        "Route is left out. It takes away the route to a LAN host",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    let effects = f.key(Key::Enter);
    assert!(matches!(&effects[..], [Effect::Update(a, _)] if *a == at(0)));
    // The last board gets another version meanwhile, and is not updated then.
    f.news(News::Answer(at(8), Ok(info("0.3.0", "05060708"))));
    let effects = f.news(News::Updated(at(0), Ok(())));
    assert!(matches!(&effects[..], [Effect::Ask(a)] if *a == at(0)));
}

#[test]
fn an_older_version_needs_another_key() {
    let mut f = relation(("0.2.0", OLD, 1, 1), ("0.1.0", 1, 0));
    assert!(f.key(Key::Char('u')).is_empty() && f.key(Key::Enter).is_empty());
    f.key(Key::Char('v'));
    let text = screen(&f, (80, 24));
    for part in [
        "Versions for Home",
        "Version 0.1.0",
        "Older",
        "On the board Version 0.2.0",
    ] {
        assert!(squeezed(&text).contains(part), "{part}: {text}");
    }
    assert!(f.key(Key::Enter).is_empty());
    let text = squeezed(&screen(&f, (80, 24)));
    assert!(
        text.contains("Version 0.1.0 replaces version 0.2.0."),
        "{text}"
    );
    assert!(text.contains("It takes away the route to a LAN host"));
    assert!(text.contains("y install the older version") && !text.contains("Enter"));
    assert!(f.key(Key::Enter).is_empty() && !f.busy());
    let effects = f.key(Key::Char('y'));
    assert!(matches!(&effects[..], [Effect::Update(a, _)] if a == HOME));

    // The board disappears from the list while the question is open.
    let mut f = relation(("0.2.0", OLD, 1, 0), ("0.1.0", 1, 0));
    f.key(Key::Char('v'));
    f.key(Key::Enter);
    f.stored(vec![device("Cabin", CABIN)]);
    f.news(News::Answer(CABIN.into(), Ok(info("0.2.0", OLD))));
    assert!(f.key(Key::Char('y')).is_empty());
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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

/// What was true for the last session must not stand for the next one.
#[test]
fn the_tunnel_is_described_only_while_the_board_answers() {
    let mut f = Fleet::new(vec![device("Home", HOME)], Vec::new(), false).0;
    let answer = |f: &mut Fleet, answer| f.news(News::Answer(HOME.into(), answer));
    let said = |f: &Fleet| {
        let card = f.cards().next().unwrap();
        let policy = card.info.and_then(|i| i.tunnel.policy());
        let text = screen(f, (80, 24));
        for shown in card.tunnel.iter().chain(&policy) {
            assert!(text.contains(shown), "{shown}: {text}");
        }
        (card.tunnel, policy)
    };
    let hybrid = Some("Hybrid (X25519 and ML-KEM-768)");
    let only_hybrid = Some("Only hybrid key exchange");
    assert_eq!(said(&f), (None, None));
    answer(&mut f, Ok(info("0.2.0", OLD)));
    assert_eq!(said(&f), (hybrid, only_hybrid));
    answer(&mut f, Err(Trouble::Silent));
    assert_eq!(said(&f), (Some("Not connected"), None));
    answer(&mut f, Ok(info("0.2.0", OLD)));
    assert_eq!(said(&f), (hybrid, only_hybrid));
    f.ask_anew(HOME);
    assert_eq!(said(&f), (None, None));

    // After a change of the service
    let (_, mut other) = info("0.2.0", OLD);
    other.tunnel = Tunnel {
        session: Some(KeyExchange::PresharedKey),
        policy: Some(KeyExchange::PresharedKey),
    };
    answer(&mut f, Ok(("portsprout_air_wireguard".into(), other)));
    let preshared = Some("X25519 with a preshared key");
    assert_eq!(said(&f), (preshared, Some("Only with the preshared key")));
    // The early version that it has returned to
    answer(&mut f, Ok(info("", OLD)));
    assert_eq!(said(&f), (Some("Key exchange not known"), None));
}

/// After the computer has slept, or without an open page for a while
#[test]
fn an_old_answer_does_not_count() {
    let mut f = Fleet::new(vec![device("Home", HOME)], Vec::new(), false).0;
    let now = store::now();
    f.news(News::Answer(HOME.into(), Ok(info("0.2.0", OLD))));
    let tunnel = |f: &Fleet| f.cards().next().unwrap().tunnel;
    let asks = |f: &mut Fleet| {
        let effects = f.tick(Duration::ZERO);
        let count = effects.iter().filter(|e| matches!(e, Effect::Ask(_)));
        count.count()
    };
    f.expire(now + 30);
    assert_eq!((tunnel(&f), asks(&mut f)), (HYBRID.session().into(), 0));
    f.expire(now + 70);
    assert_eq!(tunnel(&f), None);
    assert!(f.cards().next().unwrap().info.is_none());
    assert!(!screen(&f, (80, 24)).contains("ML-KEM"));
    // It is asked at once, and only once.
    assert_eq!((asks(&mut f), asks(&mut f)), (1, 0));
    f.news(News::Answer(HOME.into(), Ok(info("0.2.0", OLD))));
    assert_eq!(tunnel(&f), Some(HYBRID.session()));
    // The clock of the computer was set back.
    f.expire(now - 3600);
    assert_eq!(tunnel(&f), None);
    // A board that is silent stays so.
    f.news(News::Answer(HOME.into(), Err(Trouble::Silent)));
    f.expire(now + 3600);
    assert_eq!(tunnel(&f), Some("Not connected"));
}

/// The longest texts fit into the smallest window.
#[test]
fn screens() {
    let mut f = fleet();
    let want = "
   P   Portsprout   on your network                                Privacy off

    2 boards, 2 updates are ready

  › Home                      Tailscale  ▂▄▆█ 0.1.0      ↑ Update ready
    Cabin                     Tailscale  ▂▄▆█ 0.1.0      ↑ Update ready

    Home
    Address      100.64.0.15
    Networks     Example Home
    Software     Version 0.1.0
    Update       Version 0.2.0 (2027-01-15)
    Running for  2 h 2 min, signal −52 dBm
    Tunnel       Hybrid (X25519 and ML-KEM-768)
    Accepts      Only hybrid key exchange
    Memory       146 KB free, 78 KB at the lowest





  u update   v versions   a all   n name   + add   f forget   p privacy   q quit

";
    assert_eq!(screen(&f, (80, 24)), want);
    for key in ['u', 'v', 'a', 'n', '+', 'f'] {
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
        Err(explain(Trouble::NoAnswer(std::io::ErrorKind::TimedOut))),
    );
    f.news(long);
    f.news(News::Answer(HOME.into(), Ok(info("0.1.0", OLD))));
    let text = screen(&f, (80, 24));
    assert!(
        text.contains("may be busy.") && text.contains("Memory"),
        "{text}"
    );
}

fn published(version: &str, project: &str, security: u32) -> Published {
    Published {
        version: version.into(),
        date: "2027-01-15".into(),
        service: service::by_project(project).unwrap(),
        build: format!(
            "{:08x}",
            version.len() * 7 + usize::from(version.as_bytes()[2])
        ),
        security,
        options: 0,
        file: "x.bin".into(),
        size: 1,
        sha256: "0".repeat(64),
    }
}

fn catalog() -> Catalog {
    let versions = ["0.4.0-rc.1", "0.3.0", "0.2.0", "0.1.0"];
    let all = versions.iter().flat_map(|v| {
        // The first version has a known defect.
        let security = if *v == "0.1.0" { 1 } else { 2 };
        [AIR, WIREGUARD].map(|project| published(v, project, security))
    });
    Catalog {
        images: all
            .filter(|p| p.version != "0.3.0" || p.service.project == AIR)
            .collect(),
        checked: Some(store::now() - 180),
        ..Catalog::default()
    }
}

#[test]
fn published_versions_are_offered_by_service() {
    let list = vec![device("Home", HOME), device("Cabin", CABIN)];
    let (mut f, _) = Fleet::new(list, vec![release_of(AIR, "0.5.0-dev", NEW)], false);
    // Without a board or a page nobody asks GitHub.
    let (mut empty, _) = Fleet::new(Vec::new(), Vec::new(), false);
    assert!(empty.tick(Duration::from_secs(100)).is_empty());
    let looks = |effects: &[Effect]| effects.iter().any(|e| matches!(e, Effect::Look(false)));
    assert!(looks(&f.tick(Duration::from_secs(1))));
    assert!(!looks(&f.tick(Duration::from_secs(90))) && f.looking);
    f.news(News::Releases(catalog()));
    assert!(looks(&f.tick(Duration::from_secs(91))));
    f.news(News::Releases(catalog()));

    let mut home = info("0.2.0", OLD);
    home.1.security = Some(2);
    f.news(News::Answer(HOME.into(), Ok(home)));
    let mut cabin = info("0.2.0", OLD);
    (cabin.0, cabin.1.security) = (WIREGUARD.into(), Some(1));
    f.news(News::Answer(CABIN.into(), Ok(cabin)));
    let cards: Vec<_> = f.cards().collect();
    let words = |i: usize| -> Vec<_> {
        let all = cards[i].choices.iter();
        all.map(|c| (&c.id[..], c.change.word())).collect()
    };
    assert_eq!(
        words(0),
        [
            ("0.4.0-rc.1", "Newer"),
            ("0.3.0", "Newer"),
            ("0.2.0", "Different build"),
            ("0.1.0", "Not possible"),
            ("local", "Not possible"),
        ]
    );
    // Neither the pre-release nor the local build is the update.
    assert_eq!(cards[0].update.as_ref().unwrap().id, "0.3.0");
    assert_eq!(cards[0].choices[0].place, "2027-01-15, pre-release");
    assert!(cards[1].update.is_none() && words(1)[2] == ("0.1.0", "Older"));
    assert_eq!(cards[1].newest.as_deref(), Some("0.2.0"));
    drop(cards);

    let effects = f.update_all();
    assert!(
        matches!(&effects[..], [Effect::Update(a, Source::Published(p))] if a == HOME && p.version == "0.3.0")
    );
    assert_eq!(states(&f)[0], "Downloading");
    f.news(News::Updated(
        HOME.into(),
        Err("GitHub was not reached.".into()),
    ));
    assert_eq!(f.notice(), Some("Home: GitHub was not reached."));
    assert_eq!(states(&f)[0], "Update failed");
}

#[test]
fn the_versions_fit_on_the_screen() {
    let (mut f, _) = Fleet::new(
        vec![device("Home", HOME)],
        vec![release_of(AIR, "0.3.0-dev", NEW)],
        false,
    );
    let mut home = info("0.3.0", OLD);
    home.1.security = Some(1);
    f.news(News::Answer(HOME.into(), Ok(home)));
    f.news(News::Releases(Catalog {
        problem: Some("GitHub was not reached, because it did not answer in time.".into()),
        ..catalog()
    }));
    assert!(matches!(f.key(Key::Char('v'))[..], [Effect::Look(false)]));
    f.news(News::Releases(Catalog {
        problem: Some("GitHub was not reached, because it did not answer in time.".into()),
        ..catalog()
    }));
    for _ in 0..3 {
        f.key(Key::Down);
    }
    let want = "
   P   Portsprout   on your network                                Privacy off

    Versions for Home

    Version 0.4.0-rc.1        2027-01-15, pre-release    · Newer
    Version 0.3.0             2027-01-15                 · Different build
    Version 0.2.0             2027-01-15                 · Older
  › Version 0.1.0             2027-01-15                 · Older
    Local build 0.3.0-dev     This computer              · Older

    Version 0.1.0
    It is older than the version on the board. It lacks later corrections,
    also of security problems, and may not know every setting.

    On the board Version 0.3.0
    Checked      3 min ago
    GitHub was not reached, because it did not answer in time.




  ↑↓ move   Enter choose   r check again   Esc back   p privacy

";
    assert_eq!(screen(&f, (80, 24)), want);
    assert!(matches!(f.key(Key::Char('r'))[..], [Effect::Look(true)]));
    assert!(screen(&f, (80, 24)).contains("Asking GitHub"));
}

/// The examples are shared with the tool that makes releases and the installer page.
#[test]
fn versions_are_read_like_elsewhere() {
    let text = include_str!("../../release/examples/versions.json");
    let list = |name: &str| -> Vec<String> {
        let start = text.split_once(&format!("\"{name}\": [")).unwrap().1;
        let list = start.split_once(']').unwrap().0;
        let parts = list.split('"').skip(1).step_by(2);
        parts.map(str::to_owned).collect()
    };
    let releases = list("releases");
    let parsed: Vec<_> = releases.iter().map(|v| semver::Version::parse(v)).collect();
    let parsed: Vec<_> = parsed.into_iter().map(Result::unwrap).collect();
    assert!(parsed.len() > 10 && parsed.is_sorted_by(|a, b| a < b));
    assert!(!parsed.iter().any(is_local));
    for version in list("local") {
        assert!(is_local(&semver::Version::parse(&version).unwrap()));
        assert!(name(&version, "2c915f7d").starts_with("Local build"));
    }
}

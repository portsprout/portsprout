//! The factory reset against a simulated board on a pseudo-terminal.
mod board;

use std::io::{BufRead, Cursor, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use board::*;
use sprout::flash::{Program, Settings};
use sprout::reset;
use sprout::store::{self, Store};
use sprout::usb::Usb;
use sprout::version::Build;

const NVS_END: usize = NVS + 0x6000;

/// A list of boards in a folder that is deleted afterwards.
struct List {
    folder: std::path::PathBuf,
    store: Store,
}

impl List {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("sprout-reset-{}-{n}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let store = Store::at(folder.join("portsprout/devices"));
        Self { folder, store }
    }

    fn with_two_boards() -> Self {
        let list = Self::new();
        let runs = Build {
            project: "portsprout_air".into(),
            id: "01010101".into(),
            ..Build::default()
        };
        let change = |all: &mut Vec<_>| {
            store::remember(all, "192.0.2.17", &runs);
            store::remember(all, "192.0.2.18", &runs);
        };
        list.store.change(change).unwrap();
        list
    }

    fn addresses(&self) -> Vec<String> {
        let list = self.store.list().unwrap();
        list.into_iter().map(|d| d.address).collect()
    }
}

impl Drop for List {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// `typed` is `None` if nobody is asked. Returns also what was printed.
fn reset(board: &SimulatedBoard, list: &List, typed: Option<&str>) -> (Result<(), String>, String) {
    let mut usb = Usb::new(Some(board.path.clone()), true);
    let mut input = typed.map(|t| Cursor::new(t.to_owned()));
    let input = input.as_mut().map(|i| i as &mut dyn BufRead);
    let mut out = Vec::new();
    let result = reset::run(&mut usb, &list.store, input, &mut out);
    (result, String::from_utf8(out).unwrap())
}

fn flash(board: &SimulatedBoard) -> Vec<u8> {
    board.flash.lock().unwrap().clone()
}

/// A board that has the settings of both services, as during a change of the service.
fn both_services() -> Vec<u8> {
    let mut flash = installed_flash(0, [1; 4]);
    let settings = store(&[
        ("air", "wifi", Value::Blob(b"\x0cexample-wifinot a secret")),
        ("air", "peer", Value::Number(1)),
        ("air", "managers", Value::Blob(&[192, 0, 2, 3])),
        ("microlink", "machine_pri", Value::Blob(&[3; 32])),
        ("wg", "config", Value::Blob(&tunnel_config())),
        ("wg", "key", Value::Blob(&[5; 32])),
    ]);
    put(&mut flash, NVS, &settings);
    flash
}

/// The settings are gone and everything else is as before.
fn assert_new(now: &[u8], before: &[u8]) {
    assert!(now[NVS..NVS_END].iter().all(|&b| b == 0xff));
    assert!(now[..NVS] == before[..NVS] && now[NVS_END..] == before[NVS_END..]);
}

#[test]
fn everything_of_both_services_is_erased() {
    let mut tailscale = installed_flash(1, [1; 4]);
    put(&mut tailscale, NVS, &tailscale_settings());
    let cases = [
        (tailscale, true, false),
        (wireguard_flash([1; 4]), false, true),
        (both_services(), true, true),
    ];
    for (start, login, peer) in cases {
        let board = SimulatedBoard::start(start.clone(), Behaviour::default());
        let (result, text) = reset(&board, &List::new(), Some("erase\n"));
        assert_eq!(result, Ok(()), "{text}");
        assert_new(&flash(&board), &start);
        // Only the services that know the board
        assert_eq!(text.contains("Tailscale: remove the machine"), login);
        assert_eq!(text.contains("WireGuard: remove the [Peer]"), peer);
        assert!(text.contains("Network    example-wifi"));
        let secrets = [b"not a secret".to_vec(), vec![3; 32], vec![5; 32]];
        for secret in secrets.into_iter().chain([PRESHARED.to_vec()]) {
            let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
            let coded = sprout::wireguard::base64(&secret);
            assert!(!text.contains(&hex) && !text.contains(&coded));
            assert!(!text.contains(&*String::from_utf8_lossy(&secret)));
        }
    }
}

#[test]
fn only_the_word_confirms() {
    let start = wireguard_flash([1; 4]);
    let board = SimulatedBoard::start(start.clone(), Behaviour::default());
    let list = List::with_two_boards();
    for typed in ["", "\n", "y\n", "yes\n", "Erase\n", "erase it\n"] {
        let (result, text) = reset(&board, &list, Some(typed));
        assert_eq!(result, Err("Nothing was changed.".into()), "{typed:?}");
        assert!(text.ends_with("Type erase to continue: "));
        assert!(flash(&board) == start);
    }
    assert_eq!(list.addresses().len(), 2);
}

#[test]
fn an_interrupted_reset_can_be_repeated() {
    for sectors in [1, 3] {
        // Pages of the store can be in any order.
        let mut start = both_services();
        start.copy_within(NVS..NVS + 0x1000, NVS + 0x2000);
        start[NVS + 0x2004] = 1;
        let behaviour = Behaviour {
            dies_erasing: Some(sectors * 0x1000),
            ..Behaviour::default()
        };
        let board = SimulatedBoard::start(start.clone(), behaviour);
        let (result, text) = reset(&board, &List::new(), None);
        let why = result.unwrap_err();
        assert!(why.contains("secrets can remain") && why.contains("again"));
        assert!(!text.contains("Erased"));
        assert!(flash(&board) != start);
        assert_eq!(reset(&board, &List::new(), None).0, Ok(()));
        assert_new(&flash(&board), &start);
    }
}

#[test]
fn a_foreign_program_is_refused() {
    let mut start = foreign_flash();
    put(&mut start, NVS, &tailscale_settings());
    let board = SimulatedBoard::start(start.clone(), Behaviour::default());
    let (result, _) = reset(&board, &List::new(), None);
    let why = result.unwrap_err();
    assert!(why.contains("not Portsprout, blink") && why.contains("erase-flash"));
    assert!(flash(&board) == start);
    // Another chip, and a board without a partition table
    let other = Behaviour {
        chip: 9,
        ..Behaviour::default()
    };
    for behaviour in [other, Behaviour::default()] {
        let board = SimulatedBoard::start(blank_flash(), behaviour);
        let (result, _) = reset(&board, &List::new(), None);
        assert!(result.unwrap_err().contains("Nothing was changed."));
        assert!(flash(&board) == blank_flash());
    }
}

/// The first versions had one application, and an installation can break off.
#[test]
fn old_layouts_and_boards_that_do_not_start_are_reset() {
    let mut old = foreign_flash();
    put(&mut old, 0x10000, &image("portsprout_air", [1; 4], IMAGE));
    put(&mut old, NVS, &tailscale_settings());
    let mut broken = wireguard_flash([1; 4]);
    broken[SLOTS[0]..SLOTS[0] + 0x10000].fill(0xff);
    let mut damaged = wireguard_flash([1; 4]);
    damaged[NVS + 4] ^= 1;
    for (start, program) in [(old, "Tailscale"), (broken, "none"), (damaged, "WireGuard")] {
        let board = SimulatedBoard::start(start.clone(), Behaviour::default());
        let (result, text) = reset(&board, &List::new(), None);
        assert_eq!(result, Ok(()), "{text}");
        assert!(text.contains(&format!("Program    {program}")), "{text}");
        assert_new(&flash(&board), &start);
        // Again: there is nothing to do.
        let (result, text) = reset(&board, &List::new(), Some(""));
        assert_eq!(result, Ok(()));
        assert!(text.contains("The board has no settings.") && !text.contains("Erased"));
    }
}

#[test]
fn the_list_changes_only_on_request() {
    let left = |typed: &str| {
        let board = SimulatedBoard::start(wireguard_flash([1; 4]), Behaviour::default());
        let list = List::with_two_boards();
        let (result, text) = reset(&board, &list, Some(typed));
        assert_eq!(result, Ok(()));
        assert!(text.contains("Portsprout Air 2  192.0.2.18"));
        list.addresses()
    };
    assert_eq!(left("erase\n\n"), ["192.0.2.17", "192.0.2.18"]);
    assert_eq!(left("erase\nunknown\n"), ["192.0.2.17", "192.0.2.18"]);
    assert_eq!(left("erase\nportsprout air 2\n"), ["192.0.2.17"]);
}

/// The program itself.
#[test]
fn a_script_needs_the_flag() {
    let start = wireguard_flash([1; 4]);
    let board = SimulatedBoard::start(start.clone(), Behaviour::default());
    let list = List::with_two_boards();
    let run = |yes: &[&str]| {
        let _alone = SPAWN.lock().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(["reset", "--port", &board.path, "--no-reset"])
            .args(yes)
            .env("XDG_CONFIG_HOME", &list.folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // It can end before it reads.
        let _ = child.stdin.take().unwrap().write_all(b"erase\n");
        let mut text = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        (child.wait().unwrap().success(), text)
    };
    let (ok, text) = run(&[]);
    assert!(!ok && text.contains("--yes"), "{text}");
    assert!(flash(&board) == start);
    let (ok, text) = run(&["--yes"]);
    assert!(ok && text.contains("sprout forget BOARD"), "{text}");
    assert_new(&flash(&board), &start);
    assert_eq!(list.addresses().len(), 2);
}

/// After the reset the guide finds a board without a network.
#[test]
fn a_board_is_examined_as_new_afterwards() {
    let board = SimulatedBoard::start(wireguard_flash([1; 4]), Behaviour::default());
    assert_eq!(reset(&board, &List::new(), None).0, Ok(()));
    let found = examined(&flash(&board));
    assert!(matches!(found.program, Program::Portsprout { .. }));
    let layout = release([2; 4]).layout(&found).unwrap();
    assert_eq!(found.settings(&layout), Settings::Empty);
    assert_eq!(found.other_service(&layout, release([2; 4]).service), None);
}

//! What is written in which order, and what is said about it.
mod board;

use board::*;
use sha2::{Digest, Sha256};
use sprout::flash::*;

/// Applies the first `n` steps.
fn apply(flash: &mut [u8], plan: &Plan, n: usize) {
    for s in &plan.steps[..n] {
        let at = s.offset as usize;
        let end = at + (s.size as usize).next_multiple_of(SECTOR as usize);
        flash[at..end].fill(0xff);
        if let Some(data) = &s.data {
            put(flash, at, data);
        }
    }
}

fn build_of(board: &Board) -> String {
    match &board.program {
        Program::Portsprout { build, .. } => build.clone(),
        other => format!("{other:?}"),
    }
}

fn rows(flash: &[u8], plan: Option<&Plan>, progress: Progress) -> Vec<String> {
    let release = release([2; 4]);
    map(&examined(flash), Some(&release), plan, progress)
        .unwrap()
        .iter()
        .map(|r| {
            let glyph = |c: &Cell| match c {
                Cell::Empty => '.',
                Cell::Kept => 'k',
                Cell::Planned => 'p',
                Cell::Written => 'W',
            };
            format!(
                "{} {}",
                r.word,
                r.cells.iter().map(glyph).collect::<String>()
            )
        })
        .collect()
}

#[test]
fn a_blank_board_gets_everything_and_the_choice_of_the_slot_last() {
    let mut flash = blank_flash();
    let plan = Plan::new(&examined(&flash), &release([2; 4]), false).unwrap();
    assert_eq!((plan.target, plan.keeps_previous), (0, false));
    let areas: Vec<_> = plan.steps.iter().map(|s| s.area).collect();
    assert_eq!(areas[..17], [Area::Slot(0); 17]);
    assert_eq!(areas[17..], [Area::Startup; 9]);
    assert_eq!(plan.steps.last().unwrap().offset as usize, CHOICE + 0x1000);
    apply(&mut flash, &plan, plan.steps.len());
    assert_eq!(build_of(&examined(&flash)), "02020202");
    assert!(flash[NVS..NVS + 0x6000].iter().all(|&b| b == 0xff));
}

#[test]
fn an_update_never_touches_the_version_that_runs() {
    for (running, state) in [(0, u32::MAX), (1, u32::MAX), (0, 2), (1, 0)] {
        let mut flash = installed_flash(running, [1; 4]);
        put(&mut flash, CHOICE, &choice(running as u32 + 1, state));
        let before = flash.clone();
        let plan = Plan::new(&examined(&flash), &release([2; 4]), false).unwrap();
        assert_eq!((plan.target, plan.keeps_previous), (1 - running, true));
        // Bootloader and table are the same: only one sector selects the slot.
        assert_eq!(plan.steps.len(), 17 + 1);
        // Wherever it is interrupted, one of the two versions starts.
        for n in 0..=plan.steps.len() {
            flash.clone_from(&before);
            apply(&mut flash, &plan, n);
            let want = if n == plan.steps.len() {
                "02020202"
            } else {
                "01010101"
            };
            assert_eq!(build_of(&examined(&flash)), want, "after {n} steps");
            assert_eq!(plan.previous_starts(n), n < 17);
            assert!(plan.settings_intact(n));
            assert_eq!(flash[NVS..NVS + 0x6000], before[NVS..NVS + 0x6000]);
            let slot = SLOTS[running];
            assert_eq!(flash[slot..slot + IMAGE], before[slot..slot + IMAGE]);
        }
    }
}

/// Without a previous version that starts, repeating the installation is the only way out.
#[test]
fn an_interrupted_installation_can_be_repeated() {
    let mut tailscale = installed_flash(0, [1; 4]);
    put(&mut tailscale, NVS, &tailscale_settings());
    for (name, before, chosen) in [
        ("blank", blank_flash(), release([2; 4])),
        ("another program", foreign_flash(), release([2; 4])),
        ("update", installed_flash(1, [1; 4]), release([2; 4])),
        ("another service", tailscale, wireguard_release([2; 4])),
    ] {
        let plan = |flash: &[u8]| {
            let board = examined(flash);
            match Plan::new(&board, &chosen, false) {
                Err(ImageError::OtherSettings(_)) => Plan::new(&board, &chosen, true).unwrap(),
                plan => plan.unwrap(),
            }
        };
        let first = plan(&before);
        for n in 0..first.steps.len() {
            let mut flash = before.clone();
            apply(&mut flash, &first, n);
            // Half of the next step was done.
            let step = &first.steps[n];
            let (at, half) = (step.offset as usize, step.size as usize / 2);
            match &step.data {
                Some(data) => {
                    let end = at + data.len().next_multiple_of(SECTOR as usize);
                    flash[at..end].fill(0xff);
                    put(&mut flash, at, &data[..data.len() / 2]);
                }
                None => flash[at..at + half].fill(0xff),
            }
            let again = plan(&flash);
            apply(&mut flash, &again, again.steps.len());
            assert_eq!(build_of(&examined(&flash)), "02020202", "{name}, step {n}");
            let boot = image("bootloader", [0; 4], 20832);
            assert!(flash[..boot.len()] == boot, "{name}, step {n}");
            assert!(
                flash[0x8000..0x8c00] == table(&PARTITIONS),
                "{name}, step {n}"
            );
            let settings = match name {
                "another service" => &[0xff; 0x6000][..],
                _ => &before[NVS..NVS + 0x6000],
            };
            assert!(flash[NVS..NVS + 0x6000] == *settings, "{name}, step {n}");
        }
    }
}

#[test]
fn an_interrupted_choice_leaves_the_old_one() {
    let mut flash = installed_flash(0, [1; 4]);
    put(
        &mut flash,
        SLOTS[1],
        &image("portsprout_air", [3; 4], IMAGE),
    );
    put(&mut flash, CHOICE + 0x1000, &choice(4, u32::MAX));
    // Slot B runs now, chosen by the second entry.
    let plan = Plan::new(&examined(&flash), &release([2; 4]), false).unwrap();
    assert_eq!(plan.target, 0);
    let last = plan.steps.last().unwrap();
    assert_eq!(last.offset as usize, CHOICE);
    assert_eq!(last.data.as_ref().unwrap()[..4], 5u32.to_le_bytes());
    // Erased, but not written yet
    apply(&mut flash, &plan, plan.steps.len() - 1);
    flash[CHOICE..CHOICE + 0x1000].fill(0xff);
    assert_eq!(build_of(&examined(&flash)), "03030303");
}

#[test]
fn versions_that_the_bootloader_gave_up_do_not_count_as_running() {
    let mut flash = installed_flash(0, [1; 4]);
    put(
        &mut flash,
        SLOTS[1],
        &image("portsprout_air", [3; 4], IMAGE),
    );
    for state in [1, 3, 4] {
        put(&mut flash, CHOICE + 0x1000, &choice(2, state));
        let board = examined(&flash);
        assert_eq!(build_of(&board), "01010101", "state {state}");
        let plan = Plan::new(&board, &release([2; 4]), false).unwrap();
        let data = plan.steps.last().unwrap().data.as_ref().unwrap();
        assert_eq!((plan.target, data[0]), (1, 4));
    }
}

#[test]
fn settings_are_erased_only_on_request_and_only_after_the_slot() {
    let flash = installed_flash(0, [1; 4]);
    let plan = Plan::new(&examined(&flash), &release([2; 4]), true).unwrap();
    let at = plan.steps.iter().position(|s| s.area == Area::Settings);
    assert_eq!(at, Some(17));
    assert!(plan.settings_intact(16));
    // The step can have begun.
    assert!(!plan.settings_intact(17));
    assert!(plan.previous_starts(17));
}

#[test]
fn another_program_is_replaced_with_its_partition_table() {
    let flash = foreign_flash();
    let board = examined(&flash);
    assert_eq!(board.program, Program::Other(Some("blink".into())));
    let plan = Plan::new(&board, &release([2; 4]), false).unwrap();
    assert_eq!((plan.target, plan.keeps_previous), (0, false));
    assert_eq!(plan.steps.len(), 17 + 9);
    let lone = Release::new(&image("portsprout_air", [2; 4], IMAGE), None).unwrap();
    assert_eq!(
        Plan::new(&board, &lone, false).unwrap_err(),
        ImageError::NoBootFiles
    );
    // A board with the layout does not need the other files.
    let board = examined(&installed_flash(0, [1; 4]));
    assert_eq!(Plan::new(&board, &lone, false).unwrap().steps.len(), 18);
}

#[test]
fn the_map_shows_what_is_there_and_what_changes() {
    let flash = installed_flash(1, [1; 4]);
    let plan = Plan::new(&examined(&flash), &release([2; 4]), false).unwrap();
    let progress = |done| Progress {
        done,
        ..Progress::default()
    };
    let empty = "empty ..............................";
    let old = "old kkkkkkkkkkkkkkkkk.............";
    assert_eq!(
        rows(&flash, None, progress(0)),
        [
            "keep kkkkkkkk.",
            "keep k.....",
            empty,
            "keep kkkkkkkkkkkkkkkkk............."
        ]
    );
    assert_eq!(
        rows(&flash, Some(&plan), progress(0)),
        [
            "write kkkkkkkkp",
            "keep k.....",
            "write ppppppppppppppppp.............",
            old
        ]
    );
    assert_eq!(
        rows(&flash, Some(&plan), progress(10)),
        [
            "write kkkkkkkkp",
            "keep k.....",
            "write WWWWWWWWWWppppppp.............",
            old
        ]
    );
    let failed = Progress {
        done: 10,
        failed: true,
        started: false,
    };
    assert_eq!(
        rows(&flash, Some(&plan), failed)[2].split(' ').next(),
        Some("failed")
    );
    assert_eq!(
        rows(&flash, Some(&plan), progress(18)),
        [
            "done kkkkkkkkW",
            "keep k.....",
            "done WWWWWWWWWWWWWWWWW.............",
            old
        ]
    );

    let flash = blank_flash();
    let plan = Plan::new(&examined(&flash), &release([2; 4]), false).unwrap();
    let mut end = progress(26);
    assert_eq!(
        rows(&flash, Some(&plan), end)[..2],
        ["done WWWWWWWWW", "empty ......"]
    );
    end.started = true;
    assert_eq!(rows(&flash, Some(&plan), end)[1], "new kkkkkk");

    let flash = foreign_flash();
    let plan = Plan::new(&examined(&flash), &release([2; 4]), true).unwrap();
    assert_eq!(rows(&flash, Some(&plan), progress(0))[1], "erase pppppp");
    assert_eq!(rows(&flash, Some(&plan), progress(18))[1], "empty ......");
}

#[test]
fn settings_are_recognised() {
    let layout = Table::parse(&table(&PARTITIONS)).unwrap().layout().unwrap();
    let look = |flash: &[u8]| examined(flash).settings(&layout);
    let mut flash = installed_flash(0, [1; 4]);
    let known = Settings::Portsprout(Some("example-wifi".into()));
    assert_eq!(look(&flash), known);
    // 32 bytes for the name and 63 for the passphrase
    put(&mut flash, NVS, &settings(&[b'n'; 32], &[b'p'; 63], 7));
    assert_eq!(look(&flash), Settings::Portsprout(Some("n".repeat(32))));
    // A name cannot control the terminal.
    put(&mut flash, NVS, &settings(b"a\x1b[2J", b"not a secret", 0));
    assert_eq!(look(&flash), Settings::Portsprout(Some("a?[2J".into())));
    // The entry was deleted.
    flash[NVS + 32] &= !(3 << 2);
    assert_eq!(look(&flash), Settings::Portsprout(None));
    flash[NVS + 5] ^= 1;
    assert_eq!(look(&flash), Settings::Unreadable);
    flash[NVS..NVS + 0x6000].fill(0xff);
    assert_eq!(look(&flash), Settings::Empty);
    flash[NVS + 0x5fff] = 0;
    assert_eq!(look(&flash), Settings::Unreadable);
    let mut flash = foreign_flash();
    let mut other = settings(b"example-wifi", b"not a secret", 0);
    other.truncate(0x1000);
    other[32..64].fill(0xff);
    put(&mut flash, NVS, &other);
    assert_eq!(look(&flash), Settings::Other);
}

/// The settings above equal the output of nvs_partition_gen 0.4.0 of ESP-IDF
/// for the same values, so the reader is tested with the real format.
#[test]
fn the_simulated_settings_have_the_format_of_esp_idf() {
    let hash = Sha256::digest(settings(b"example-wifi", b"not a secret", 0x0102_0304));
    let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hash,
        "b3298506856915f82b7ff2ddfc29f2b51a192a6377581dbc9d3d70ed847e95d9"
    );
    let hash = Sha256::digest(store(&[
        ("wg", "config", Value::Blob(&tunnel_config())),
        ("wg", "limit", Value::Blob(&[0; 8])),
        ("wg", "key", Value::Blob(&[5; 32])),
        ("air", "wifi", Value::Blob(b"\x0cexample-wifinot a secret")),
        ("air", "peer", Value::Number(0x0102_0304)),
    ]));
    let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hash,
        "57d0bf80e13f0cb3a9e002300c99328cb97a564d2b1168c1d368f0ae5e355bd6"
    );
}

#[test]
fn the_settings_of_another_service_are_erased_only_with_consent() {
    let tailscale = |settings: &[u8]| {
        let mut f = installed_flash(0, [1; 4]);
        put(&mut f, NVS, settings);
        f
    };
    let mut foreign = foreign_flash();
    put(&mut foreign, NVS, &tailscale_settings());
    let mut both = wireguard_flash([1; 4]);
    let config = tunnel_config();
    let values = [
        ("microlink", "machine_pri", Value::Blob(&[3; 32])),
        ("wg", "config", Value::Blob(&config)),
        ("wg", "key", Value::Blob(&[5; 32])),
    ];
    put(&mut both, NVS, &store(&values));
    let (login, peer) = (release([2; 4]), wireguard_release([2; 4]));
    for (name, flash, chosen, other) in [
        ("update", tailscale(&tailscale_settings()), &login, None),
        ("update", wireguard_flash([1; 4]), &peer, None),
        (
            "with an identity",
            tailscale(&tailscale_settings()),
            &peer,
            Some("Tailscale"),
        ),
        // It has a network and no identity yet.
        (
            "before the login",
            installed_flash(0, [1; 4]),
            &peer,
            Some("Tailscale"),
        ),
        (
            "unreadable",
            tailscale(&[0x55; 0x6000]),
            &peer,
            Some("Tailscale"),
        ),
        ("back", wireguard_flash([1; 4]), &login, Some("WireGuard")),
        ("another program", foreign.clone(), &peer, Some("Tailscale")),
        ("another program", foreign, &login, None),
        // The service that runs keeps what it uses.
        ("leftovers", both.clone(), &peer, None),
        ("leftovers", both, &login, Some("WireGuard")),
        ("blank", blank_flash(), &peer, None),
        ("no settings", tailscale(&[0xff; 0x6000]), &peer, None),
    ] {
        let board = examined(&flash);
        let layout = chosen.layout(&board).unwrap();
        let found = board.other_service(&layout, chosen.service);
        assert_eq!(found.map(|s| s.name), other, "{name}");
        let plan = Plan::new(&board, chosen, false);
        match other {
            None => assert!(plan.is_ok(), "{name}"),
            Some(_) => {
                assert!(matches!(plan, Err(ImageError::OtherSettings(_))), "{name}");
                let plan = Plan::new(&board, chosen, true).unwrap();
                let erased = |s: &Step| s.area == Area::Settings && s.data.is_none();
                assert!(plan.steps.iter().any(erased), "{name}");
            }
        }
    }
}

#[test]
fn keys_are_noticed() {
    let layout = Table::parse(&table(&PARTITIONS)).unwrap().layout().unwrap();
    let holds = |f: &[u8]| examined(f).holds_keys(&layout);
    assert!(holds(&wireguard_flash([1; 4])));
    assert!(!holds(&installed_flash(0, [1; 4])));
    // The name of the space alone is not a key.
    let mut flash = wireguard_flash([1; 4]);
    flash[NVS + 33..NVS + 64].fill(0);
    flash[NVS + 32] &= 0b10;
    assert!(!holds(&flash));
}

#[test]
fn images_are_checked() {
    let good = image("portsprout_air", [1, 2, 0xab, 4], 5000);
    let load = |b: &[u8]| Release::new(b, None).map(|r| r.build);
    assert_eq!(load(&good), Ok("0102ab04".into()));
    // Bytes after the hash are not part of the program.
    assert_eq!(load(&[&good[..], &[0; 9]].concat()), Ok("0102ab04".into()));
    let with = |at: usize, v: u8| {
        let mut b = good.clone();
        b[at] = v;
        load(&b).unwrap_err()
    };
    assert_eq!(with(0, 0), ImageError::NotAnImage);
    assert_eq!(with(12, 9), ImageError::OtherChip);
    assert_eq!(with(3000, 0), ImageError::Damaged);
    assert_eq!(with(1, 9), ImageError::Damaged);
    assert_eq!(load(&good[..4000]).unwrap_err(), ImageError::Damaged);
    assert_eq!(load(&[]).unwrap_err(), ImageError::NotAnImage);
    // The name decides, also if it only starts with that of a service.
    for name in [
        "blink",
        "portsprout_air_wireguard_qemu",
        "portsprout_ai",
        "",
    ] {
        let other = image(name, [0; 4], 5000);
        assert_eq!(load(&other).unwrap_err(), ImageError::UnknownProgram);
    }
    let service = |name| {
        Release::new(&image(name, [0; 4], 5000), None)
            .unwrap()
            .service
    };
    assert_eq!(service("portsprout_air").name, "Tailscale");
    assert_eq!(service("portsprout_air_wireguard").name, "WireGuard");
    let large = Release::new(&image("portsprout_air", [0; 4], 0x1e_0010), Some(boot())).unwrap();
    assert!(matches!(
        Plan::new(&examined(&blank_flash()), &large, false),
        Err(ImageError::TooLarge { .. })
    ));
    assert!(matches!(
        Plan::new(
            &examined(&blank_flash()[..2 << 20]),
            &release([0; 4]),
            false
        ),
        Err(ImageError::FlashTooSmall { .. })
    ));
}

#[test]
fn only_sound_layouts_with_two_slots_are_written() {
    let ok = |p: &[(u8, u8, u32, u32)]| Table::parse(&table(p)).unwrap().layout().is_some();
    assert!(ok(&PARTITIONS));
    for (i, change) in [
        (0, (1, 2, 0x8000, 0x6000)),          // settings over the table
        (2, (1, 0, 0x10000, 0x1000)),         // half a choice
        (3, (0, 0, 0x20000, 0x1e_0000)),      // no slot for updates
        (3, (0, 0x10, 0x21000, 0x1d_f000)),   // not aligned
        (4, (0, 0x11, 0x1f_0000, 0x1e_0000)), // slots overlap
    ] {
        let mut p = PARTITIONS;
        p[i] = change;
        assert!(!ok(&p), "{change:x?}");
    }
    assert_eq!(Table::parse(&[0xff; 0xc00]), None);
}

//! Returns a board on USB to the state before its first setup, and says what else
//! belongs to an end of its use.
//!
//! The flasher erases the settings area. This needs no program that runs on the board,
//! and works with every version of the firmware.
use std::fmt::Write as _;
use std::io::{self, BufRead, Write};

use crate::device::{Device, Fault, Port};
use crate::flash::{Program, Settings};
use crate::service::{Access, SERVICES, Service};
use crate::store::{self, Store};
use crate::work::{examine, reconnect};

/// What the user types to confirm
pub const WORD: &str = "erase";

/// `answers` is `None` if nobody is asked.
pub fn run(
    device: &mut dyn Device,
    store: &Store,
    mut answers: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<(), String> {
    let result = reset(device, &mut answers, out);
    // Also after a refusal the board runs again.
    let started = device.restart();
    let services = result?;
    if started.is_err() {
        print(
            out,
            "Disconnect the board and connect it again to start it.\n",
        )?;
    }
    finish(store, answers, out, &services)
}

/// Returns the services that can know the board.
fn reset(
    device: &mut dyn Device,
    answers: &mut Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<Vec<&'static Service>, String> {
    let unchanged = |f| format!("{} Nothing was changed.", explain(f));
    let port = one(device.ports())?;
    let board = examine(device, port.clone()).map_err(unchanged)?;
    if let Program::Other(name) = &board.program {
        let name = name.as_ref().map_or(String::new(), |n| format!(", {n}"));
        return Err(format!(
            "The board has a program that is not Portsprout{name}. Nothing was changed.\n\
             To erase the whole flash:\n  esptool --chip esp32c3 --port {} erase-flash",
            port.path
        ));
    }
    let (area, settings, keys) = board.own_settings().ok_or(
        "The board has no settings area of Portsprout. Nothing was changed.\n\
         To install the firmware, run sprout.",
    )?;
    let services = involved(board.service(), &keys);

    let program = match &board.program {
        Program::Portsprout { service, build } => format!("{}, build {build}", service.name),
        _ => "none".into(),
    };
    let mut text = format!("Board      {}\nProgram    {program}\n", board.chip.mac);
    if settings == Settings::Empty {
        text += "\nThe board has no settings. Nothing was changed.\n";
        print(out, &text)?;
        return Ok(services);
    }
    if let Settings::Portsprout(Some(network)) = &settings {
        let _ = writeln!(text, "Network    {network}");
    }
    text += "\n\
        A factory reset erases from this board:\n\
        - its Wi-Fi networks with their passphrases\n\
        - the list of computers that may manage it\n\
        - the settings of its tunnel, and the keys that identify it in the VPN\n\n\
        This cannot be undone. The installed program stays. The board cannot be reached\n\
        until it is set up again over USB.\n\n";
    print(out, &text)?;
    if let Some(input) = answers {
        // The board runs while the question is open, and stays so without an answer.
        device.restart().map_err(unchanged)?;
        if ask(*input, out, &format!("Type {WORD} to continue: "))? != WORD {
            return Err("Nothing was changed.".into());
        }
        reconnect(device, &port, &board.chip.mac).map_err(unchanged)?;
    }
    // This also checks that the area is empty.
    device.erase(area.start, area.len() as u32).map_err(|f| {
        format!(
            "{} The reset is not complete, and secrets can remain.\n\
             Run sprout reset again.",
            explain(f)
        )
    })?;
    print(out, "Erased and checked. The board starts as a new one.\n")?;
    Ok(services)
}

/// What a reset does not do, and the entry in the list of this computer.
fn finish(
    store: &Store,
    answers: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
    services: &[&'static Service],
) -> Result<(), String> {
    let mut text = String::from("\nStill to do:\n");
    for s in services {
        let _ = writeln!(text, "- {}", removal(s));
    }
    let _ = writeln!(
        text,
        "- Delete backups of the flash. They contain the old passphrases and keys."
    );
    print(out, &text)?;
    let unusable = |e| format!("The list of boards cannot be used: {e}.");
    let list = store.list().map_err(unusable)?;
    if list.is_empty() {
        return Ok(());
    }
    let Some(input) = answers else {
        return print(
            out,
            "\nThe list of this computer was not changed. sprout devices shows it, and\n\
             sprout forget BOARD removes a board from it.\n",
        );
    };
    let mut text = String::from("\nBoards in the list of this computer:\n");
    for d in &list {
        let _ = writeln!(text, "  {}  {}", d.name, d.address);
    }
    print(out, &text)?;
    let question = "Name of this board to remove it from the list, or Enter to keep all: ";
    let answer = ask(input, out, question)?;
    if answer.is_empty() {
        return Ok(());
    }
    let Some(d) = store::find(&list, &answer) else {
        return print(out, "No board has this name. The list was not changed.\n");
    };
    store
        .change(|all| all.retain(|o| o.address != d.address))
        .map_err(unusable)?;
    print(out, &format!("{} was removed from the list.\n", d.name))
}

/// The services that can know the board: all, if nothing on it tells.
fn involved(runs: Option<&'static Service>, keys: &[&'static Service]) -> Vec<&'static Service> {
    let known = |s: &&'static Service| runs == Some(*s) || keys.contains(s);
    let some: Vec<_> = SERVICES.iter().filter(known).collect();
    if some.is_empty() {
        SERVICES.iter().collect()
    } else {
        some
    }
}

/// How the access of a board to its network ends. Only the provider or the peer can
/// do this.
fn removal(service: &Service) -> String {
    let how = match service.access {
        Access::Login => {
            "remove the machine, by default portsprout-air, in the admin console:\n  \
             https://login.tailscale.com/admin/machines"
        }
        Access::Peer => {
            "remove the [Peer] section of the board from the configuration of its\n  \
             peer, and load the configuration again."
        }
    };
    format!("{}: {how}", service.name)
}

/// Said after a board was removed from the list. `None` if its service is unknown.
pub fn forgotten(service: Option<&'static Service>) -> String {
    let mut text = String::from(
        "Removed from the list of this computer. The board keeps running and keeps its\n\
         access to the VPN. To end the access:\n",
    );
    for s in involved(service, &[]) {
        let _ = writeln!(text, "- {}", removal(s));
    }
    text + "To erase the networks and keys on the board: sprout reset"
}

fn one(ports: Vec<Port>) -> Result<Port, String> {
    let mut ports = ports.into_iter();
    let first = ports
        .next()
        .ok_or("No board was found on USB. Use a cable that carries data.")?;
    let others: Vec<_> = ports.map(|p| p.path).collect();
    if others.is_empty() {
        return Ok(first);
    }
    Err(format!(
        "Several boards are connected. Choose one with --port:\n  {}\n  {}",
        first.path,
        others.join("\n  ")
    ))
}

fn ask(input: &mut dyn BufRead, out: &mut dyn Write, question: &str) -> Result<String, String> {
    print(out, question)?;
    let mut line = String::new();
    input.read_line(&mut line).map_err(broken)?;
    Ok(line.trim().to_owned())
}

fn print(out: &mut dyn Write, text: &str) -> Result<(), String> {
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(broken)
}

fn broken(e: io::Error) -> String {
    format!("The terminal does not work: {e}.")
}

fn explain(fault: Fault) -> String {
    match fault {
        Fault::NoAnswer => {
            "The board does not answer. Hold BOOT, press RESET, release BOOT, and try again.".into()
        }
        Fault::Busy => "Another program uses the port.".into(),
        Fault::Denied => {
            "This user may not open the port. Its group is often dialout or uucp.".into()
        }
        Fault::OtherChip(name) => format!("This is an {name}. Portsprout runs on the ESP32-C3."),
        Fault::Locked => "This board accepts only signed or encrypted programs.".into(),
        Fault::Lost => "The board stopped answering.".into(),
        Fault::Mismatch => "The settings area is not empty after it was erased.".into(),
        Fault::OtherBoard => "This is a different board.".into(),
        Fault::Stopped | Fault::File(_) => "Stopped.".into(),
    }
}

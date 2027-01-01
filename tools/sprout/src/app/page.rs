//! The same guide for the browser: every screen as a page, and the answers to it.
use super::*;
use crate::json::Fields;
use crate::page::{Does, Field as Input, Item, Kind, Page, Phase, Sign as Mark};
use crate::store;
use crate::wireguard;

const PASSWORD: &str = "Over the cable to the board, which stores it unencrypted. This page and \
                        sprout do not keep it.";
const EXAMPLE: &str = "[Interface]\nAddress = 198.51.100.2/32\n\n[Peer]\n\
                       PublicKey = <public key of the server>\nPresharedKey = <from wg genpsk>\n\
                       Endpoint = vpn.example.com:51820\nAllowedIPs = 198.51.100.1/32\n\
                       PersistentKeepalive = 25";
const CONNECT: &str = "cable=on board=on";
const ONLINE: &str = "cable=on board=on wifi=on net=on";

fn fact(name: &'static str, value: impl Into<String>) -> Item {
    checked(name, None, value, "")
}

fn checked(
    name: &'static str,
    sign: impl Into<Option<Mark>>,
    value: impl Into<String>,
    note: impl Into<String>,
) -> Item {
    Item::Fact {
        name,
        sign: sign.into(),
        value: value.into(),
        note: note.into(),
        copy: false,
    }
}

fn choice(name: &str, text: &str, note: &str) -> Item {
    Item::Choice {
        name: name.into(),
        text: text.into(),
        note: note.into(),
        chosen: false,
    }
}

fn more(title: &'static str, body: Vec<Item>) -> Item {
    let open = false;
    Item::More { title, open, body }
}

fn main(label: &str, answer: &'static str) -> (String, Kind, Does) {
    (label.into(), Kind::Main, Does::Answer(answer))
}

fn other(label: &str, answer: &'static str) -> (String, Kind, Does) {
    (label.into(), Kind::Other, Does::Answer(answer))
}

/// The pages and the box of the router call it a password.
fn plain(text: &str) -> String {
    text.replace("passphrase", "password")
}

/// The board that was set up, in the list of this computer
pub struct Listed {
    pub name: String,
    /// In the tunnel
    pub address: String,
    /// Whether this computer has an answer from it through the tunnel
    pub reached: Option<bool>,
}

impl App {
    /// The board is written to or read, and must not be left alone.
    pub fn is_busy(&self) -> bool {
        matches!(self.screen, Screen::Writing { .. } | Screen::Saving { .. })
    }

    fn id(&self) -> &'static str {
        match &self.screen {
            Screen::Search { .. } => "search",
            Screen::Ports { .. } => "ports",
            Screen::Reading => "reading",
            Screen::Firmware { .. } => "firmware",
            Screen::ImageFile { .. } => "image",
            Screen::OtherService { .. } => "other service",
            Screen::Network { .. } => "network",
            Screen::TunnelFile { .. } => "tunnel",
            Screen::WiFi { .. } => "wifi",
            Screen::OldSettings { .. } => "old settings",
            Screen::Backup { .. } => "backup",
            Screen::BackupFile => "backup file",
            Screen::Saving { .. } => "saving",
            Screen::Review => "review",
            Screen::Writing { asking: false } => "writing",
            Screen::Writing { asking: true } => "stop",
            Screen::Starting {
                report: Some(Report::WifiDown(_)),
            } => "refused",
            Screen::Starting { .. } => "starting",
            Screen::Login { .. } => "login",
            Screen::PublicKey { .. } => "public key",
            Screen::Online { .. } => "online",
            Screen::Trouble(_) => "trouble",
        }
    }

    /// Does what a page asks for. `id`: the page that the user saw. If another one has
    /// come since, the answer does not count.
    pub fn answer(&mut self, id: &str, answer: &str, fields: &Fields) -> Vec<Effect> {
        if id != self.id() {
            return Vec::new();
        }
        self.notice = None;
        match answer {
            "next" => self.next(fields),
            "change" | "skip" => self.choice(1),
            "save" => self.choice(0),
            "back" => self.back(),
            "stop" => self.letter('s'),
            "again" => self.letter('w'),
            "another" => self.letter('n'),
            // Only the passphrase was wrong.
            "retry" if id == "refused" && !self.has_peer() => {
                if self.keeps_network() {
                    self.ssid = self.network_name();
                    self.managers = self.proposed_managers();
                }
                self.enter_again(1);
                self.wifi(fields, true)
            }
            _ => Vec::new(),
        }
    }

    fn choice(&mut self, number: usize) -> Vec<Effect> {
        match self.place() {
            Some((at, count)) if number < count => *at = number,
            _ => return Vec::new(),
        }
        self.enter()
    }

    fn next(&mut self, fields: &Fields) -> Vec<Effect> {
        if let Some(number) = fields.text("at") {
            return number
                .parse()
                .map_or_else(|_| Vec::new(), |n| self.choice(n));
        }
        match self.screen {
            Screen::WiFi { installed, .. } => return self.wifi(fields, installed),
            Screen::Review => {
                if let Some(label) = fields.text("label") {
                    self.label = label.into();
                }
                if self.label_problem().is_some() {
                    return Vec::new();
                }
            }
            Screen::ImageFile { .. } | Screen::BackupFile => {
                if !self.fill(Field::Path, fields, "path") {
                    return Vec::new();
                }
            }
            Screen::TunnelFile { installed } => {
                if let Some(text) = fields.secret("file") {
                    let read = wireguard::parse(text.bytes()).map_err(TunnelError::Problem);
                    self.tunnel_read(read, installed);
                }
                return Vec::new();
            }
            _ => {}
        }
        self.enter()
    }

    fn wifi(&mut self, fields: &Fields, installed: bool) -> Vec<Effect> {
        // A passphrase that was typed before is not shown, and an empty field keeps it.
        let kept = fields.secret("passphrase").is_none_or(Secret::is_empty);
        let all = [
            (Field::Name, "name"),
            (Field::Passphrase, "passphrase"),
            (Field::Managers, "managers"),
        ];
        for (at, (field, name)) in all.into_iter().enumerate() {
            if !(field == Field::Passphrase && kept) && !self.fill(field, fields, name) {
                self.screen = Screen::WiFi { at, installed };
                return Vec::new();
            }
        }
        self.wifi_entered(2, installed)
    }

    /// Replaces what stands in a field, if the page has it.
    fn fill(&mut self, field: Field, fields: &Fields, name: &str) -> bool {
        let Some(value) = fields.secret(name) else {
            return true;
        };
        self.erase_in(field, true);
        let fits = self.type_in(field, value.bytes());
        if !fits {
            self.notice = Some("This is too long, or has characters that do not work.".into());
        }
        fits
    }

    fn label_problem(&self) -> Option<String> {
        store::name_problem(self.label()?)
    }

    fn proposed_managers(&self) -> String {
        let own = self.own.filter(|_| !self.has_peer());
        own.map_or_else(String::new, |a| a.to_string())
    }

    /// The one page that stays from the first block until the board is on its way.
    /// `now`: the part that goes on, and how far it has come
    fn phases(&self, now: usize, note: String) -> Vec<Item> {
        let total = self.plan.as_ref().map_or(0, |p| p.image);
        let names = [
            "Copy Portsprout to the board".to_owned(),
            "Start the board".into(),
            format!("Join {}", self.network_name()),
            match self.has_peer() {
                true => "Connect to the server".into(),
                false => format!("Connect to {}", self.service()),
            },
        ];
        let note = |i| {
            if i == now {
                note.clone()
            } else {
                String::new()
            }
        };
        let phase = |(i, name)| Phase {
            name,
            note: note(i),
        };
        vec![
            Item::Meter {
                label: "Portsprout on the board",
                done: if now == 0 { self.written() } else { total },
                total,
            },
            Item::Phases(names.into_iter().enumerate().map(phase).collect(), now),
        ]
    }

    pub fn page(&self, listed: Option<&Listed>) -> Page {
        let mut p = Page {
            id: self.id(),
            ..Page::default()
        };
        self.lay_out(&mut p, listed);
        if let Some(notice) = &self.notice
            && !matches!(
                self.screen,
                Screen::WiFi { .. }
                    | Screen::ImageFile { .. }
                    | Screen::BackupFile
                    | Screen::Writing { .. }
            )
        {
            p.body.push(Item::Problem(notice.clone()));
        }
        p
    }

    /// The step, the title, the text and the drawing
    fn head(&self, p: &mut Page, step: u32, title: &str, text: &str, way: &str) {
        p.step = Some(step);
        p.title = title.into();
        p.text = text.into();
        p.way = way.into();
    }

    fn lay_out(&self, p: &mut Page, listed: Option<&Listed>) {
        let plug = format!("plug {CONNECT}|The computer is connected to the board");
        let tunnel =
            format!("tunnel {CONNECT}|From the board to your own device. The way is not open yet.");
        let router = format!("wifi {CONNECT}|From the board to a Wi-Fi router. Not connected yet.");
        let back = || other("Back", "back");
        let data = "Use a USB cable that carries data. sprout finds the board by itself.";
        match &self.screen {
            Screen::Search { finished } => {
                let (title, text) = match finished {
                    true => (
                        "Connect the next board.",
                        "You can remove this one. sprout finds the next one by itself.",
                    ),
                    false => ("Connect the board.", data),
                };
                let way = "plug|A USB-C plug next to an ESP32-C3 board";
                self.head(p, 1, title, text, way);
                let pause = "A board that runs already pauses while sprout looks at it.";
                p.body = vec![
                    Item::Waiting("Looking for a board".into()),
                    Item::Note(pause.into()),
                ];
                if self.now - self.since >= HELP_AFTER {
                    let steps = [
                        "Try another cable. Many only charge and carry no data.",
                        "Plug it straight into the computer, not into a hub.",
                        "Hold the button marked BOOT, press RST once, then let go of BOOT.",
                    ];
                    let help = "Nothing yet? One of these usually helps:";
                    p.body.push(Item::Status(help.into()));
                    p.body.push(Item::Steps(steps.map(str::to_owned).to_vec()));
                }
            }
            Screen::Ports { list, at } => {
                self.head(p, 1, "Which board?", "", &plug);
                p.body = list
                    .iter()
                    .enumerate()
                    .map(|(i, port)| {
                        let serial = port.serial.as_deref().unwrap_or_default();
                        choice(&format!("Board {}", i + 1), &port.path, serial)
                    })
                    .collect();
                self.choose(p, *at);
                p.actions.pop();
            }
            Screen::Reading => {
                let way = "plug cable=busy board=busy|The cable is in the board";
                self.head(p, 1, "Connect the board.", data, way);
                p.body = vec![
                    Item::Waiting("Found one. Reading what is on it".into()),
                    Item::Note("Its program pauses meanwhile.".into()),
                ];
            }
            Screen::Firmware { at } => {
                self.head(p, 2, "How do you want to reach it?", "", &tunnel);
                for (i, s) in SERVICES.iter().enumerate() {
                    let [text, note] = match (self.built(i), s.access) {
                        (None, _) => ["Not built on this computer.", "You can choose an image."],
                        (_, Access::Login) => [
                            "Sign in, and your devices reach the board.",
                            "Recommended. You need a Tailscale account.",
                        ],
                        (_, Access::Peer) => [
                            "Use a WireGuard server that you have.",
                            "Experimental. You need a file from the server.",
                        ],
                    };
                    p.body.push(choice(s.name, text, note));
                }
                p.body
                    .push(choice("Another image", "A file on this computer.", ""));
                self.choose(p, *at);
                p.actions.pop();
                let board = self.board.as_ref().map_or_else(String::new, describe);
                p.more = vec![more("The board", vec![Item::Text(board)])];
            }
            Screen::ImageFile { service } => {
                let title = match service {
                    Some(s) => format!("Where is the {} image?", s.name),
                    None => "Where is the image?".into(),
                };
                let text = "Give the path of an application image. A new board also needs the \
                            bootloader. sprout finds it next to the image in a build folder.";
                self.head(p, 2, &title, text, &tunnel);
                self.ask_path(p, "File on this computer", "Continue");
            }
            Screen::OtherService { .. } => {
                let old = self.replaced().map_or("", |s| s.name);
                let new = self.release.as_ref().map_or("", |r| r.service.name);
                let text = format!(
                    "This removes the board’s {old} identity and its Wi-Fi network. You set it \
                     up again afterwards. Only a backup can bring them back, and you can save \
                     one before anything is erased."
                );
                let way = format!("tunnel {ONLINE} vpn=broken|The tunnel will be closed");
                self.head(p, 2, &format!("Change to {new}?"), &text, &way);
                let change = format!("Change to {new}");
                p.actions = vec![
                    (change, Kind::Danger, Does::Answer("change")),
                    other(&format!("Keep {old}"), "back"),
                ];
            }
            Screen::Network { at } => {
                let name = self.stored_network().unwrap_or_default();
                let title = "Keep its Wi-Fi?";
                self.head(p, if self.has_peer() { 2 } else { 3 }, title, "", &router);
                let keep = format!("Stays on {name}.");
                for (what, [title, a, b]) in self.network_choices() {
                    let kept = what == NetworkChoice::Keep;
                    p.body.push(choice(title, if kept { &keep } else { a }, b));
                }
                self.choose(p, *at);
            }
            Screen::TunnelFile { installed } => {
                let text = "The board makes its own private key, so the file must not contain one.";
                self.head(
                    p,
                    if *installed { 4 } else { 2 },
                    "Add the file from your server.",
                    text,
                    &tunnel,
                );
                if *installed {
                    let start = "The board starts over for this and gets a new public key.";
                    p.body = vec![Item::Text(start.into())];
                }
                let file = Does::File("next");
                p.actions = vec![("Choose a file".into(), Kind::Main, file)];
                if !installed {
                    p.actions.push(back());
                }
                let rules = "One server, IPv4 only, and always a preshared key. Leave out \
                             PrivateKey, DNS and ListenPort. The page names a line that has to \
                             change.";
                let body = vec![Item::Code(EXAMPLE.into()), Item::Text(rules.into())];
                p.more = vec![more("What the file must contain", body)];
            }
            Screen::WiFi { at, installed } => {
                let text = "The one in the place where the board will stay.";
                self.head(
                    p,
                    if *installed { 4 } else { 3 },
                    "Which Wi-Fi will it use?",
                    text,
                    &router,
                );
                let error = |i| match &self.notice {
                    Some(n) if i == *at => plain(n),
                    _ => String::new(),
                };
                p.body = vec![
                    Item::Field(Input {
                        name: "name",
                        label: "Network name",
                        value: self.ssid.clone(),
                        hint:
                            "2.4 GHz with a password (WPA2 or newer). The board cannot use 5 GHz, \
                               or a network with a sign-in page."
                                .into(),
                        error: error(0),
                        ..Input::default()
                    }),
                    self.password(error(1)),
                    Item::More {
                        title: "Who may manage the board",
                        open: !error(2).is_empty(),
                        body: vec![self.managing(error(2))],
                    },
                ];
                p.actions = vec![main("Continue", "next")];
                if !installed {
                    p.actions.push(back());
                }
                let goes = vec![Item::Text(PASSWORD.into())];
                p.more = vec![more("Where the password goes", goes)];
            }
            Screen::OldSettings { .. } => {
                let (title, text) = if self.settings() == Settings::Other {
                    (
                        "Another program left settings on the board.",
                        "Keep them only if you want to return to that program.",
                    )
                } else {
                    (
                        "The settings on the board are not readable.",
                        "Portsprout may not start with them. Erase them, unless you need them.",
                    )
                };
                self.head(p, 4, title, text, &plug);
                p.body = vec![
                    choice("Keep them", "Nothing is erased.", ""),
                    choice("Erase them", "Clears the settings area.", ""),
                ];
                self.choose(p, usize::from(self.erase));
            }
            Screen::Backup { .. } => {
                let lost = self
                    .replaced()
                    .map(|s| format!("Installing Portsprout erases the identity of {}.", s.name));
                let stays = self.preview().is_some_and(|p| p.keeps_previous);
                let first = match &lost {
                    Some(text) => text,
                    None if stays => "The previous version stays on the board.",
                    None => "Installing Portsprout replaces the program on the board.",
                };
                let text = format!(
                    "{first} A backup lets you put everything back later. It can contain \
                     passwords and private keys, so keep the file to yourself."
                );
                self.head(p, 4, "Save a backup first?", &text, &plug);
                p.actions = vec![
                    main("Save a backup", "save"),
                    other("Continue without one", "skip"),
                    back(),
                ];
            }
            Screen::BackupFile => {
                let text = "The backup is a copy of everything on the board. Only you can read the \
                            file. Do not share it.";
                self.head(p, 4, "Where should it go?", text, &plug);
                self.ask_path(p, "File on this computer", "Save");
            }
            Screen::Saving { bytes } => {
                let total = self.board.as_ref().map_or(0, |b| b.chip.flash);
                let way = "plug cable=back board=busy|The board sends its contents to the computer";
                self.head(
                    p,
                    4,
                    "Saving the backup.",
                    "Leave the cable connected.",
                    way,
                );
                p.body = vec![
                    Item::Meter {
                        label: "The backup",
                        done: *bytes,
                        total,
                    },
                    Item::Status(self.pace(*bytes, total)),
                ];
                p.actions = vec![other("Stop", "back")];
            }
            Screen::Review => self.lay_out_review(p, &plug),
            Screen::Writing { asking: true } => {
                let done = self.progress.done;
                let text = match &self.plan {
                    Some(plan) if plan.previous_starts(done) => {
                        "The previous version stays on the board."
                    }
                    _ => {
                        "The board may not start until you install Portsprout again. Nothing else \
                         is affected."
                    }
                };
                self.head(p, 4, "Stop the installation?", text, &plug);
                p.actions = vec![main("Keep installing", "back"), other("Stop", "stop")];
            }
            Screen::Writing { asking: false } => {
                let way = "plug cable=busy board=busy|The computer writes to the board";
                let title = "Installing Portsprout.";
                self.head(p, 4, title, "Leave the cable connected.", way);
                let total = self.plan.as_ref().map_or(0, |p| p.image);
                let note = match &self.notice {
                    Some(notice) => notice.clone(),
                    None if self.can_stop() => self.pace(self.written(), total),
                    None => "Almost done. This takes some seconds and cannot be stopped.".into(),
                };
                p.body = self.phases(0, note);
                if self.can_stop() && self.notice.is_none() {
                    p.actions = vec![other("Stop", "back")];
                }
            }
            Screen::Starting { report } => self.lay_out_start(p, report.as_ref()),
            Screen::Login { url } => {
                let way = format!(
                    "tunnel {ONLINE} vpn=busy|The board is on Wi-Fi. The tunnel to your device is \
                     not open yet."
                );
                let text = "Your account decides which network the board joins. This page continues \
                            by itself.";
                self.head(p, 5, "Sign in to Tailscale.", text, &way);
                let wait = "Waiting for your sign-in";
                p.body = vec![Item::Waiting(wait.into())];
                p.actions = vec![
                    (
                        "Open Tailscale".into(),
                        Kind::Main,
                        Does::Open(url.0.clone()),
                    ),
                    (
                        "Copy the link".into(),
                        Kind::Other,
                        Does::Copy(url.0.clone()),
                    ),
                ];
                let approval = "Your network may have device approval. An administrator then \
                                approves the board in the Tailscale console.";
                let who = "Do not share the link. Whoever opens it decides which network the board \
                           joins.";
                let body = vec![
                    Item::Text(approval.into()),
                    Item::Text(who.into()),
                    Item::Code(url.0.clone()),
                ];
                p.more = vec![more("If nothing happens after the sign-in", body)];
            }
            Screen::PublicKey { key } => {
                let way = format!(
                    "tunnel {ONLINE} vpn=busy|The board is on Wi-Fi. The server does not answer \
                     yet."
                );
                let key = base64(key);
                let mut code = format!("[Peer]\nPublicKey = {key}");
                let (title, text) = match &self.tunnel {
                    Some(t) => {
                        code += "\nPresharedKey = <the same as in your file>";
                        code += &format!("\nAllowedIPs = {}/32", t.address);
                        (
                            "Tell your server about it.",
                            "Add this to the configuration of the server. The board connects by \
                             itself when the server knows it.",
                        )
                    }
                    None => (
                        "The server does not answer yet.",
                        "Check that the server is reachable and knows this key.",
                    ),
                };
                self.head(p, 5, title, text, &way);
                let wait = "Waiting for the server";
                p.body = vec![Item::Code(code.clone()), Item::Waiting(wait.into())];
                p.actions = vec![("Copy".into(), Kind::Main, Does::Copy(code))];
            }
            Screen::Online {
                signal, unplugged, ..
            } => self.lay_out_end(p, *signal, *unplugged, listed),
            Screen::Trouble(t) => {
                let (step, way) = match t.again {
                    Again::Write => (4, "plug cable=broken board=on|The cable is interrupted"),
                    Again::BackupFile => (4, &plug[..]),
                    Again::WiFi => (4, "wifi cable=on board=on wifi=broken|The way stops here"),
                    _ => (1, "plug cable=on board=broken|The board does not answer"),
                };
                self.head(p, step, &t.title, &t.note, way);
                // The button says the same as the step with the key.
                let steps = t.steps.iter().filter(|s| !s.starts_with("Press Enter"));
                let steps: Vec<_> = steps.cloned().collect();
                p.body = match &steps[..] {
                    [] => Vec::new(),
                    [one] => vec![Item::Text(one.clone())],
                    _ => vec![Item::Steps(steps)],
                };
                let again = match t.again {
                    Again::Write => "Install again",
                    Again::BackupFile => "Choose another place",
                    Again::WiFi => "Enter it again",
                    _ => "Try again",
                };
                p.actions = vec![main(again, "next")];
                let log = self.log.iter().map(|l| l.trim_start()).collect::<Vec<_>>();
                p.more = vec![more("Details", vec![Item::Code(log.join("\n"))])];
            }
        }
    }

    /// What the installation takes away for good, unless there is a backup
    fn lost(&self) -> Option<String> {
        let program = self.board.as_ref().map(|b| &b.program);
        let lost = match program {
            _ if let Some(old) = self.replaced() => format!(
                "This erases the board’s {} identity, its keys and its Wi-Fi network.",
                old.name
            ),
            Some(Program::Other(name)) => {
                let name = name
                    .as_ref()
                    .map_or_else(String::new, |n| format!(" “{n}”"));
                let also = if self.erases() {
                    ", and everything that it has stored"
                } else {
                    ""
                };
                format!("This removes the program{name} from the board{also}.")
            }
            _ if self.erases() => "This erases the settings and the identity of the board.".into(),
            _ => return None,
        };
        Some(match self.backup {
            BackupState::Saved(_) => format!("{lost} Your backup can bring it back."),
            _ => format!("{lost} There is no backup, so you cannot undo it."),
        })
    }

    fn lay_out_review(&self, p: &mut Page, plug: &str) {
        let lost = self.lost();
        let title = match lost {
            Some(_) => "Replace what is on the board?",
            None => "Ready to install.",
        };
        self.head(p, 4, title, "", plug);
        p.body.extend(lost.clone().map(Item::Warning));
        p.body.push(fact("Connection", self.service()));
        if let Some(t) = self.tunnel.as_ref().filter(|_| !self.keeps_network()) {
            p.body
                .push(fact("Tunnel", format!("{} to {}", t.address, t.host)));
        }
        let network = self.network_name();
        if !network.is_empty() {
            p.body.push(fact("Wi-Fi", network));
        }
        if self.keeps_network() {
            let stays = "The Wi-Fi network and all settings stay as they are.";
            p.body.push(Item::Text(stays.into()));
        } else {
            let who = match &self.managers().unwrap_or_default()[..] {
                [] => "The cable only".into(),
                [one] if self.own == Some(*one) => "This computer, or the cable".into(),
                [_] => "One other computer, or the cable".into(),
                all => format!("{} computers, or the cable", all.len()),
            };
            p.body.push(fact("Managed from", who));
        }
        if let BackupState::Saved(path) = &self.backup {
            p.body.push(fact("Backup", path.clone()));
        }
        let mut hint = "Where is it, or what is it for? Such as Living room. Only the list on \
                        this computer shows it."
            .to_owned();
        if !self.has_peer() {
            hint += " In Tailscale, the board appears as portsprout-air.";
        }
        p.body.push(Item::Field(Input {
            name: "label",
            label: "Name (optional)",
            value: self.label.clone(),
            hint,
            error: self.label_problem().unwrap_or_default(),
            ..Input::default()
        }));
        // The Enter key presses the main button only.
        let install = match lost {
            Some(_) => (
                "Replace and install".into(),
                Kind::Danger,
                Does::Answer("next"),
            ),
            None => main("Install", "next"),
        };
        p.actions = vec![install, other("Back", "back")];
        let view = self.view();
        let slot = view.title.trim_end_matches('?').to_owned() + ".";
        let build = self.release.as_ref().map_or("", |r| &r.build);
        let checks = format!(
            "Build {build}. The image is complete, and is for the ESP32-C3 (SHA-256). It is not \
             checked who made it. Every block is compared after it is written."
        );
        let body = vec![Item::Text(slot), Item::Text(checks)];
        p.more = vec![more("What is installed", body)];
    }

    /// Marks the choice and adds the buttons.
    fn choose(&self, p: &mut Page, at: usize) {
        for (i, item) in p.body.iter_mut().enumerate() {
            if let Item::Choice { chosen, .. } = item {
                *chosen = i == at;
            }
        }
        p.actions = vec![main("Continue", "next"), other("Back", "back")];
    }

    fn ask_path(&self, p: &mut Page, label: &'static str, button: &str) {
        p.body = vec![Item::Field(Input {
            name: "path",
            label,
            value: self.path.clone(),
            error: self.notice.clone().unwrap_or_default(),
            ..Input::default()
        })];
        p.actions = vec![main(button, "next"), other("Back", "back")];
    }

    fn password(&self, error: String) -> Item {
        let known = !self.passphrase.is_empty();
        Item::Field(Input {
            name: "passphrase",
            label: "Password",
            placeholder: if known { "Entered already" } else { "" },
            hidden: true,
            error,
            ..Input::default()
        })
    }

    fn managing(&self, error: String) -> Item {
        // The first proposal. An empty field after that is an answer.
        let value = match self.ssid.is_empty() && self.managers.is_empty() {
            true => self.proposed_managers(),
            false => self.managers.clone(),
        };
        let hint = format!(
            "The {} addresses of up to four computers, with commas between them. They can update \
             the board and add Wi-Fi networks without the cable. If this is empty, only the cable \
             works.",
            if self.has_peer() {
                "tunnel"
            } else {
                "Tailscale"
            }
        );
        Item::Field(Input {
            name: "managers",
            label: "Computers that may manage the board",
            value,
            hint,
            error,
            ..Input::default()
        })
    }

    fn lay_out_start(&self, p: &mut Page, report: Option<&Report>) {
        let v = self.view();
        let text = match v.body.first() {
            Some(Block::Text(t)) => plain(t),
            _ => String::new(),
        };
        let tunnel = |state| format!("tunnel {ONLINE} vpn={state}|The board is on Wi-Fi");
        let installing = |p: &mut Page, now, note: String, way: &str| {
            let title = "Installing Portsprout.";
            self.head(p, 4, title, "Leave the cable connected.", way);
            p.body = self.phases(now, note);
        };
        match report {
            None | Some(Report::Ready { .. }) => {
                let starting = "plug cable=on board=busy|The board starts";
                installing(p, 1, "This takes some seconds.".into(), starting);
                if v.body.len() > 1 {
                    let help = "Nothing heard yet. Press the button marked RST on the board.";
                    p.body.push(Item::Status(help.into()));
                }
            }
            Some(Report::WifiDown(_)) => {
                let way = format!("wifi {CONNECT} wifi=broken|The way stops before the Wi-Fi");
                let text = format!("{text} Portsprout is installed.");
                self.head(p, 4, &v.title, &text, &way);
                if self.has_peer() {
                    p.actions = vec![main("Enter it again", "again")];
                } else {
                    p.body = vec![self.password(String::new())];
                    p.actions = vec![
                        main("Try again", "retry"),
                        other("Use another network", "again"),
                    ];
                }
            }
            Some(Report::Waiting) => {
                let way =
                    format!("wifi {CONNECT} wifi=busy|The board is joining the Wi-Fi network");
                installing(p, 2, text, &way);
            }
            Some(Report::Refused | Report::Error) => {
                self.head(p, 4, &v.title, &text, &tunnel("broken"));
            }
            Some(Report::Reconnecting) => self.head(p, 4, &v.title, &text, &tunnel("busy")),
            Some(_) => installing(p, 3, text, &tunnel("busy")),
        }
    }

    fn lay_out_end(
        &self,
        p: &mut Page,
        signal: Option<i8>,
        unplugged: bool,
        listed: Option<&Listed>,
    ) {
        let reached = listed.and_then(|l| l.reached);
        let vpn = self.service();
        let network = self.network_name();
        let name = listed.map_or("The board", |l| &l.name);
        let connected = format!("{name} is connected.");
        let (title, text) = match (reached, unplugged) {
            (Some(true), false) => (
                &connected[..],
                "Unplug it and give it power anywhere within range of this Wi-Fi network. Any USB \
                 power supply works.",
            ),
            (Some(true), true) => (
                &connected[..],
                "It runs without this cable, and this computer reaches it.",
            ),
            (_, true) => (
                "The cable was removed.",
                "Connect the board to any USB power supply within range of this Wi-Fi network. It \
                 starts by itself, and this page shows when it answers.",
            ),
            (None, false) => (
                "Almost there.",
                "Portsprout is installed and online. This computer now tries to reach it.",
            ),
            (Some(false), false) => (
                "Not reachable yet.",
                "Portsprout is installed and online, but this computer does not reach it.",
            ),
        };
        p.step = Some(5);
        (p.title, p.text) = (title.into(), text.into());
        let there = if self.has_peer() {
            "The server answers"
        } else {
            "Signed in"
        };
        // Without the cable only an answer through the tunnel says how the board is.
        if unplugged && reached != Some(true) {
            let waits = "Waiting for the board";
            let before = format!("It was connected to {network}.");
            p.body.push(checked("Wi-Fi", Mark::Wait, waits, before));
            p.body.push(checked(vpn, Mark::Wait, waits, ""));
        } else {
            // The board measured it where the cable was.
            let signal = signal.filter(|_| !unplugged);
            let weak = signal.is_some_and(|s| s < WEAK);
            let note = signal.map_or_else(String::new, |s| {
                let dbm = s.unsigned_abs();
                match weak {
                    true => format!(
                        "Weak signal (−{dbm} dBm). Large files may fail. Move the board closer to \
                         the router."
                    ),
                    false => format!("Good signal (−{dbm} dBm)"),
                }
            });
            let sign = if weak { Mark::Warn } else { Mark::Ok };
            let on = format!("Connected to {network}");
            p.body.push(checked("Wi-Fi", sign, on, note));
            p.body.push(Item::Fact {
                name: vpn,
                sign: Some(Mark::Ok),
                value: there.into(),
                note: listed.map_or_else(String::new, |l| l.address.clone()),
                copy: listed.is_some(),
            });
        }
        let (sign, answer) = match reached {
            Some(true) => (Mark::Ok, "Reaches it"),
            Some(false) if !unplugged => (Mark::No, "Does not reach it"),
            _ => (Mark::Wait, "Trying"),
        };
        p.body.push(checked("This computer", sign, answer, ""));
        if reached == Some(false) && !unplugged {
            let steps: &[&str] = if self.has_peer() {
                &[
                    "Turn on the WireGuard tunnel on this computer.",
                    "Check that AllowedIPs on this computer contains the address of the board.",
                    "Check that the server passes traffic from this computer to the board.",
                ]
            } else {
                &[
                    "Open Tailscale on this computer and check that it is connected.",
                    "Check that you are signed in to the same Tailscale network as the board.",
                    "If your network has its own access rules, let this computer reach the board.",
                ]
            };
            let steps = steps.iter().map(|&s| s.to_owned()).collect();
            let wait = "This page tries again by itself. The board keeps running if you finish.";
            p.body.push(Item::Steps(steps));
            p.body.push(Item::Waiting(wait.into()));
        }
        if self.tunnel.is_some() {
            let text = "You can delete the file with the preshared key.";
            p.body.push(Item::Note(text.into()));
        }
        if reached == Some(true) {
            let not = "Other devices on this Wi-Fi network stay closed until you share one.";
            p.body.push(Item::Note(not.into()));
        }
        p.actions = match listed.filter(|_| reached == Some(true)) {
            Some(l) => {
                let show = Does::Show(l.address.clone());
                vec![(format!("Go to {}", l.name), Kind::Main, show)]
            }
            None => vec![main("Finish", "leave")],
        };
        p.actions.push(other("Set up another", "another"));
        p.way = match (reached, unplugged) {
            (Some(true), _) => {
                format!("tunnel charger {ONLINE} vpn=on you=on|The way to this computer is open")
            }
            (_, true) => "tunnel charger|The board waits for power".into(),
            _ => {
                format!(
                    "tunnel charger {ONLINE} vpn=on you=busy|The board is in the VPN. This computer \
                     does not reach it yet."
                )
            }
        };
    }
}

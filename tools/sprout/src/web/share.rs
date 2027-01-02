//! The services that a board shares, for the page. `sprout::access` decides.
use std::sync::Mutex;

use sprout::access::{self, Access, Edit, Plan, Protocol, Route, Sent, Service};
use sprout::json::{Fields, Json};
use sprout::remote::Remote;

use super::{Answer, State, random};

/// A plan that a person sees and has not agreed to yet
pub struct Question {
    address: String,
    /// Another page can have asked something else meanwhile.
    id: String,
    plan: Plan,
}

/// `None` if the action has nothing to do with services
pub fn act(
    state: &Mutex<State>,
    action: &str,
    address: &str,
    board: &Remote,
    fields: &Fields,
) -> Option<Result<Answer, String>> {
    Some(match action {
        "access" => access::look(board).map(|a| shown(&a)),
        "share" => share(state, address, board, fields),
        "plan" => question(state, address),
        "agree" => agree(state, address, board, fields),
        "verify" => verify(board),
        _ => return None,
    })
}

/// Sends what only closes, and keeps everything else until a person agrees.
fn share(
    state: &Mutex<State>,
    address: &str,
    board: &Remote,
    fields: &Fields,
) -> Result<Answer, String> {
    let plan = Plan::new(edit(fields)?, &access::look(board)?)?;
    if !plan.asks {
        let sent = access::send(board, &plan).map_err(plain)?;
        return finish(state, address, board, sent);
    }
    let id = random(8).map_err(|e| format!("The system gave no random number: {e}."))?;
    state.lock().unwrap().question = Some(Question {
        address: address.into(),
        id,
        plan,
    });
    Ok(vec![("asks", true.into())])
}

fn edit(fields: &Fields) -> Result<Edit, String> {
    let text = |name| fields.text(name).unwrap_or_default().trim();
    let one = || vec![text("service").to_owned()];
    Ok(match text("do") {
        "allow" => {
            let host = text("host").parse();
            let host = host.map_err(|_| "Enter the IPv4 address of the device.")?;
            let port = text("port");
            if port.is_empty() || port.contains('=') {
                return Err("Enter one port, such as 443 or udp:53.".into());
            }
            Edit::Allow {
                host,
                services: vec![Service::parse(&format!("{port}={}", text("name")))?],
                router: false,
            }
        }
        "remove" => Edit::Remove(one()),
        "enable" => Edit::Enable(one()),
        "disable" => Edit::Disable(one()),
        "on" => Edit::On,
        "off" => Edit::Off,
        "clear" => Edit::Clear,
        _ => return Err("The page and sprout do not fit together.".into()),
    })
}

fn question(state: &Mutex<State>, address: &str) -> Result<Answer, String> {
    let state = state.lock().unwrap();
    let waits = state.question.as_ref().filter(|q| q.address == address);
    let q = waits.ok_or("Nothing waits for an answer.")?;
    Ok(vec![
        ("id", q.id[..].into()),
        ("route", q.plan.route.as_ref().map(route).into()),
        ("conditions", q.plan.conditions().into()),
        ("warnings", q.plan.warnings().into()),
    ])
}

fn agree(
    state: &Mutex<State>,
    address: &str,
    board: &Remote,
    fields: &Fields,
) -> Result<Answer, String> {
    let id = fields.text("id");
    let is_it = |q: &&Question| q.address == address && Some(&q.id[..]) == id;
    let plan = {
        let state = state.lock().unwrap();
        let waits = state.question.as_ref().filter(is_it);
        let why = "This is not the last change that was prepared. Start again.";
        waits.ok_or(why)?.plan.clone()
    };
    // After an error the question stays. The board refuses a plan that is too old.
    let sent = access::send(board, &plan).map_err(plain)?;
    let mut locked = state.lock().unwrap();
    if locked.question.as_ref().is_some_and(|q| is_it(&q)) {
        locked.question = None;
    }
    drop(locked);
    finish(state, address, board, sent)
}

/// What the board shares after a change
fn finish(
    state: &Mutex<State>,
    address: &str,
    board: &Remote,
    sent: Sent,
) -> Result<Answer, String> {
    let after = match sent {
        Sent::Done(after) => after,
        Sent::Restarts => {
            let after = access::wait(board);
            let mut state = state.lock().unwrap();
            let effects = state.fleet.ask_anew(address);
            state.carry_out(effects);
            after?
        }
    };
    Ok(shown(&after))
}

fn verify(board: &Remote) -> Result<Answer, String> {
    let found = access::verify(board, |a| board.reach(a))?
        .into_iter()
        .map(|f| Json::Object(vec![("good", f.good.into()), ("text", f.text.into())]));
    Ok(vec![("found", found.collect::<Vec<_>>().into())])
}

/// The page has no options as the command has.
fn plain(why: String) -> String {
    why.replace(
        "To allow it, add --router.",
        "Only the command sprout access can allow it, with --router.",
    )
}

fn shown(a: &Access) -> Answer {
    use access::State::*;
    let (sign, word) = match a.state {
        Empty => ("no", "None"),
        Off => ("no", "Turned off"),
        OtherNetwork => ("warn", "Closed on this network"),
        NeedsConfirmation => ("warn", "Closed until you confirm the network"),
        NeedsApproval => ("wait", "Waiting for approval in the VPN"),
        NeedsRestart => ("wait", "Closed until the restart"),
        ControlSilent => ("warn", "Closed without the VPN"),
        Open => ("ok", "Open"),
        Unreadable | Unsuitable | Unsupported => ("warn", "Closed"),
        Unknown => ("warn", "Not known"),
    };
    vec![
        ("sign", sign.into()),
        ("word", word.into()),
        ("summary", a.summary().into()),
        ("evidence", a.evidence().into()),
        ("on", a.route.as_ref().is_some_and(Route::is_on).into()),
        ("empty", (a.state == Empty).into()),
        (
            "elsewhere",
            matches!(a.state, OtherNetwork | NeedsConfirmation).into(),
        ),
        ("approval", (a.state == NeedsApproval).into()),
        (
            "room",
            a.route
                .as_ref()
                .is_none_or(|r| r.services.len() < access::SERVICES)
                .into(),
        ),
        ("route", a.route.as_ref().map(route).into()),
    ]
}

fn route(r: &Route) -> Json {
    let service = |s: &Service| {
        let port = match s.protocol {
            Protocol::Tcp => s.port.to_string(),
            Protocol::Udp => format!("udp:{}", s.port),
        };
        Json::Object(vec![
            ("id", format!("{}:{}", s.protocol.name(), s.port).into()),
            ("name", s.name[..].into()),
            ("port", port.into()),
            (
                "place",
                format!("{} port {}", s.protocol.name().to_uppercase(), s.port).into(),
            ),
            ("at", format!("{}:{}", r.host, s.port).into()),
            ("on", s.on.into()),
        ])
    };
    let services: Vec<_> = r.services.iter().map(service).collect();
    Json::Object(vec![
        ("host", r.host.to_string().into()),
        ("network", r.network.title().into()),
        ("services", services.into()),
    ])
}

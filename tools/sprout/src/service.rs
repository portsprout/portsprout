//! The services that a board can run.
//!
//! A further service is one more entry in [`SERVICES`]. If it admits a board in a
//! new way, [`Access`] gets a variant, `app::Question` the question and
//! `link::Provisioning` the frame that carries the answer.

/// How a board gets access to the network of its service.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    /// The board shows a login link.
    Login,
    /// The board gets a configuration, and its peer the public key of the board.
    Peer,
}

#[derive(Debug, PartialEq)]
pub struct Service {
    /// The project name in the application descriptor. It identifies the service.
    pub project: &'static str,
    /// How the program introduces itself on the USB port.
    pub greeting: &'static str,
    /// Where the program keeps its keys in the settings (NVS namespace).
    pub keys: &'static str,
    pub name: &'static str,
    pub summary: [&'static str; 2],
    pub access: Access,
}

pub static SERVICES: [Service; 2] = [
    Service {
        project: "portsprout_air",
        greeting: "portsprout-air 1",
        keys: "microlink",
        name: "Tailscale",
        summary: [
            "You sign in with an account in the browser.",
            "Easiest. Finds a way through most networks.",
        ],
        access: Access::Login,
    },
    Service {
        project: "portsprout_air_wireguard",
        greeting: "portsprout-air wireguard 1",
        keys: "wg",
        name: "WireGuard",
        summary: [
            "Experimental. Uses a file from your server.",
            "The server needs an address that can be reached.",
        ],
        access: Access::Peer,
    },
];

pub fn by_project(name: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|s| s.project == name)
}

pub fn known(project: &str) -> Result<&'static Service, String> {
    by_project(project)
        .ok_or_else(|| format!("The board runs {project}, which sprout does not know."))
}

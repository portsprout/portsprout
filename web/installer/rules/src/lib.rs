//! The rules of `sprout` for the installer in the browser. Images, settings, the order
//! of writing, the frames and the WireGuard file are the modules of the tool itself, so
//! that the page and the terminal decide alike. These modules must stay free of
//! terminals, files and ports.
#[path = "../../../../tools/sprout/src/device.rs"]
pub mod device;
#[path = "../../../../tools/sprout/src/flash.rs"]
pub mod flash;
#[path = "../../../../tools/sprout/src/link.rs"]
pub mod link;
#[path = "../../../../tools/sprout/src/secret.rs"]
pub mod secret;
#[path = "../../../../tools/sprout/src/service.rs"]
pub mod service;
#[path = "../../../../tools/sprout/src/wireguard.rs"]
pub mod wireguard;

mod installer;
#[cfg(target_family = "wasm")]
mod page;

pub use installer::Installer;

use super::managers::{self, Managers};
use super::networks::{self, Networks};
use super::serve::{Client, serve};
use super::usb::{self, Stage};
use super::{change, kind, parse_wifi, route, service, slip, usb_buffers, wipe};
use core::ffi::{CStr, c_char, c_int, c_void};

unsafe extern "C" {
    fn air_usb_start(rx: u32, tx: u32);
    fn air_usb_read(buf: *mut u8, len: usize, ms: u32) -> c_int;
    fn air_usb_write(buf: *const u8, len: usize, ms: u32) -> bool;
    // Only in an image with the hardened profile. See main/hardened.h.
    fn air_blocked() -> c_int;
    fn air_button() -> bool;
    fn air_hardened_reset();
    fn air_wifi_start(ssid: *const u8, ssid_len: usize, pass: *const u8, pass_len: usize) -> bool;
    fn air_wifi_use(ssid: *const u8, ssid_len: usize, pass: *const u8, pass_len: usize) -> bool;
    fn air_wifi_up() -> bool;
    fn air_rssi() -> c_int;
    fn air_saved(buf: *mut u8, len: usize, peer: &mut u32) -> usize;
    fn air_save(buf: *const u8, len: usize, peer: u32) -> bool;
    fn air_save_peer(peer: u32) -> bool;
    fn air_forget();
    fn air_get(area: *const c_char, name: *const c_char, buf: *mut u8, len: usize) -> usize;
    fn air_put(area: *const c_char, name: *const c_char, buf: *const u8, len: usize) -> bool;
    fn air_erase(area: *const c_char) -> bool;
    fn air_random(buf: *mut u8, len: usize);
    fn air_peer_address(fd: c_int) -> u32;
    fn air_ota_begin(size: u32) -> bool;
    fn air_ota_write(buf: *const u8, len: usize) -> bool;
    fn air_ota_finish(complete: bool) -> bool;
    fn air_ota_expect(name: &[u8; 32]);
    fn air_unconfirmed() -> bool;
    fn air_confirm();
    fn air_restart();
    fn air_rollback_if_unreachable();
    fn air_uptime() -> u32;
    fn air_build(out: &mut [u8; 4]);
    fn air_name(out: &mut [u8; 32]);
    fn air_version(out: &mut [u8; 41]);
    fn air_uplink_start() -> bool;
    fn air_uplink_input(packet: *const u8, len: usize);
    fn air_heap(out: &mut [u32; 3]);
    fn air_memory(out: *mut u8, len: usize) -> usize;
    fn air_listen(ip: u32, port: u16) -> c_int;
    fn air_accept(listener: c_int) -> c_int;
    fn air_spawn_server() -> bool;
    fn air_sleep(ms: u32);
    fn lwip_recv(fd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize;
    fn lwip_send(fd: c_int, buf: *const c_void, len: usize, flags: c_int) -> isize;
    fn lwip_close(fd: c_int) -> c_int;
    fn abort() -> !;
}

const HARDENED: bool = cfg!(feature = "hardened");
const NEEDS_LOGIN: c_int = 8;
const CONNECTED: c_int = 4;
pub const PORT: u16 = 7777;

// The main task has little stack. The buffer is only there while a frame is sent.
#[inline(never)]
fn frame(kind: u8, body: &[u8]) {
    const { assert!(route::MAX_ANSWER > 256) }; // the longest login link
    let mut out = [0; 2 * route::MAX_ANSWER + 3];
    if let Some(n) = slip::encode(kind, body, &mut out) {
        unsafe { air_usb_write(out.as_ptr(), n, 100) };
    }
}

/// Whoever has the board in hand can also replace its program, so this is not restricted. On a
/// hardened board `usb::accepts` decides.
#[inline(never)]
fn route_over_usb(request: &[u8]) {
    let mut out = [0; route::MAX_ANSWER];
    let n = service::route(request, !unsafe { air_unconfirmed() }, &mut out);
    frame(kind::ROUTE_ANSWER, &out[..n]);
    if route::restarts(&out) {
        unsafe { air_sleep(1000) }; // for the answer to leave
        unsafe { air_restart() }
    }
}

/// Sends one IP packet to the USB uplink. Called on the lwIP thread only.
/// A full buffer drops the packet, as a network interface would.
#[unsafe(no_mangle)]
unsafe extern "C" fn air_packet_out(packet: *const u8, len: usize, out: *mut u8, out_len: usize) {
    let (packet, out) = unsafe {
        (
            core::slice::from_raw_parts(packet, len),
            core::slice::from_raw_parts_mut(out, out_len),
        )
    };
    if let Some(n) = slip::encode(kind::PACKET_OUT, packet, out) {
        unsafe { air_usb_write(out.as_ptr(), n, 20) };
    }
}

fn status(state: c_int) -> [u8; 18] {
    let mut heap = [0; 3];
    unsafe { air_heap(&mut heap) };
    let mut body = [0; 18];
    body[17] = unsafe { air_rssi() } as i8 as u8;
    body[0] = state as u8;
    body[1..5].copy_from_slice(&service::ip().to_be_bytes());
    for (slot, v) in body[5..].as_chunks_mut::<4>().0.iter_mut().zip(heap) {
        *slot = v.to_be_bytes();
    }
    body
}

#[derive(PartialEq)]
enum Phase {
    Unprovisioned,
    WaitWifi,
    Online,
    Failed,
}

/// Belongs to the main task until Wi-Fi starts, and then to the task that handles
/// its events.
static mut NETWORKS: Networks = Networks::new();

/// Starts Wi-Fi with an SSID and a passphrase, and the stored networks after it.
fn join(credentials: &[u8], stored: bool) -> Phase {
    let networks = unsafe { &mut *core::ptr::addr_of_mut!(NETWORKS) };
    let first = networks.add(credentials);
    if stored {
        networks.add_stored(&Flash);
    }
    let ok = first
        && networks.current().is_some_and(|(s, p)| unsafe {
            air_wifi_start(s.as_ptr(), s.len(), p.as_ptr(), p.len())
        });
    if ok && service::prepare() {
        Phase::WaitWifi
    } else {
        Phase::Failed
    }
}

/// Called after a connection to Wi-Fi has ended or was not possible.
#[unsafe(no_mangle)]
extern "C" fn air_wifi_failed(worked: bool) {
    service::network_left();
    let networks = unsafe { &mut *core::ptr::addr_of_mut!(NETWORKS) };
    if networks.failed(worked)
        && let Some((s, p)) = networks.current()
    {
        unsafe { air_wifi_use(s.as_ptr(), s.len(), p.as_ptr(), p.len()) };
    }
}

/// Belongs to the main task until the service starts, and then to the task that
/// serves its clients.
static mut MANAGERS: Managers = [0; managers::MAX];

fn start_service(list: &Managers) -> bool {
    unsafe { MANAGERS = *list };
    service::start(list[0])
}

/// The storage in flash.
pub struct Flash;

impl change::Store for Flash {
    fn get(&self, area: &CStr, name: &CStr, buf: &mut [u8]) -> Option<usize> {
        let n = unsafe { air_get(area.as_ptr(), name.as_ptr(), buf.as_mut_ptr(), buf.len()) };
        (n <= buf.len()).then_some(n)
    }
    fn put(&mut self, area: &CStr, name: &CStr, value: &[u8]) -> bool {
        unsafe { air_put(area.as_ptr(), name.as_ptr(), value.as_ptr(), value.len()) }
    }
    fn erase(&mut self, area: &CStr) -> bool {
        unsafe { air_erase(area.as_ptr()) }
    }
    fn reserve(&mut self, peer: u32) -> bool {
        unsafe { air_save_peer(peer) }
    }
    fn random(&mut self, out: &mut [u8]) {
        unsafe { air_random(out.as_mut_ptr(), out.len()) }
    }
}

fn own_name() -> change::Name {
    let mut out = [0; 32];
    unsafe { air_name(&mut out) };
    out
}

/// Runs on the main task and never returns.
#[unsafe(no_mangle)]
extern "C" fn air_main() -> ! {
    static mut DECODER: slip::Decoder<1504> = slip::Decoder::new();
    // This function is the only user and runs once.
    let decoder = unsafe { &mut *core::ptr::addr_of_mut!(DECODER) };
    let mut buf = [0u8; 256];
    let mut phase = Phase::Unprovisioned;
    let (mut idle, mut last, mut serving) = (0u32, -1, false);
    let mut list = [0; managers::MAX];
    if !unsafe { air_unconfirmed() } {
        change::settle(&own_name(), &mut Flash);
    }
    let n = unsafe { air_saved(buf.as_mut_ptr(), buf.len(), &mut list[0]) };
    // After a change of the service the others are addresses of the previous network.
    list = match change::reserved(&own_name(), &Flash) {
        Some(next) => [next, 0, 0, 0],
        None if n > 0 => managers::stored(list[0], &Flash),
        None => list,
    };
    let (rx, tx) = usb_buffers(n > 0);
    unsafe { air_usb_start(rx, tx) };
    let blocked = if HARDENED {
        unsafe { air_blocked() }
    } else {
        0
    };
    if blocked != 0 {
        phase = Phase::Failed;
    } else if n > 0 {
        phase = join(&buf[..n], true);
        wipe(&mut buf);
    }
    let closed = HARDENED && (n > 0 || blocked != 0);
    loop {
        let n = unsafe { air_usb_read(buf.as_mut_ptr(), buf.len(), 20) }.max(0) as usize;
        let mut secret = false;
        for &b in &buf[..n] {
            let Some(received) = decoder.push(b) else {
                continue;
            };
            let (&mut kind, body) = received.split_first_mut().unwrap();
            let stage = match phase {
                _ if closed => Stage::Closed,
                Phase::Unprovisioned => Stage::Empty,
                _ => Stage::Setup,
            };
            if HARDENED && !usb::accepts(kind, stage, || unsafe { air_button() }) {
                continue;
            }
            match kind {
                kind::FORGET if HARDENED => unsafe { air_hardened_reset() },
                kind::PACKET_IN if phase == Phase::Online => unsafe {
                    air_uplink_input(body.as_ptr(), body.len())
                },
                kind::PEER => list = managers::parse(body).unwrap_or_default(),
                kind::CONFIG if phase == Phase::Unprovisioned => {
                    if !service::configure(body) {
                        phase = Phase::Failed;
                    }
                }
                kind::WIFI | kind::WIFI_SAVE if phase == Phase::Unprovisioned => {
                    let save = kind == kind::WIFI_SAVE && parse_wifi(body).is_some();
                    phase = if save
                        // The network comes last: with it the board has all settings.
                        && !(service::save()
                            && managers::store(&list, &mut Flash)
                            && unsafe { air_save(body.as_ptr(), body.len(), list[0]) })
                    {
                        Phase::Failed
                    } else {
                        join(body, save)
                    };
                }
                kind::ROUTE if body.len() <= route::MAX_LEN => route_over_usb(body),
                // After a failure the board does not restart, which tells that it has not
                // erased everything.
                kind::FORGET => {
                    if service::forget() {
                        unsafe { air_forget() }
                    }
                }
                kind::USB_UPLINK if phase == Phase::Unprovisioned => {
                    // The radio also runs without a network: it feeds the
                    // hardware random generator, and the memory use is real.
                    let ok = unsafe {
                        air_wifi_start(core::ptr::null(), 0, core::ptr::null(), 0)
                            && service::prepare()
                            && air_uplink_start()
                            && start_service(&list)
                    };
                    phase = if ok { Phase::Online } else { Phase::Failed };
                }
                _ => {}
            }
            if matches!(kind, kind::CONFIG | kind::WIFI | kind::WIFI_SAVE) {
                secret = true;
                decoder.wipe(); // before it holds a part of the next frame
            }
        }
        if secret {
            wipe(&mut buf);
        }
        if phase == Phase::WaitWifi && unsafe { air_wifi_up() } {
            phase = if start_service(&list) {
                Phase::Online
            } else {
                Phase::Failed
            };
        }

        if phase == Phase::Online {
            service::check_network();
        }

        // About once a second when idle, and at once when the state changes.
        idle += if n == 0 { 20 } else { 1 };
        let state = match phase {
            Phase::Online => service::state(),
            Phase::Failed if blocked != 0 => blocked,
            Phase::Failed => 255,
            _ => 254,
        };
        if state == last && idle < 1000 {
            continue;
        }
        idle = 0;
        unsafe { air_rollback_if_unreachable() };
        if phase == Phase::Unprovisioned {
            frame(kind::READY, service::READY);
        } else if closed {
            frame(kind::STATUS, &usb::state_only(&status(state)));
        } else {
            frame(kind::STATUS, &status(state));
            if let Some(key) = service::public_key() {
                frame(kind::PUBLIC_KEY, &key);
            }
        }
        if state == NEEDS_LOGIN && last != state && !closed {
            let mut url = [0; 256];
            let len = service::login_url(&mut url);
            if len > 0 {
                frame(kind::LOGIN_URL, &url[..len]);
            } else {
                last = -1; // not ready yet, ask again
                continue;
            }
        }
        if state == CONNECTED && !serving {
            // Without memory for the task, the next status tries again.
            serving = unsafe { air_spawn_server() };
        }
        last = state;
    }
}

/// A connected socket.
struct Socket(c_int);

impl Client for Socket {
    fn recv(&mut self, buf: &mut [u8]) -> isize {
        unsafe { lwip_recv(self.0, buf.as_mut_ptr().cast(), buf.len(), 0) }
    }
    fn send(&mut self, buf: &[u8]) -> isize {
        unsafe { lwip_send(self.0, buf.as_ptr().cast(), buf.len(), 0) }
    }
    fn address(&self) -> u32 {
        unsafe { air_peer_address(self.0) }
    }
    fn managers(&self) -> Managers {
        unsafe { MANAGERS }
    }
    fn set_managers(&mut self, list: &Managers) -> bool {
        // An unconfirmed image does not decide who may update the previous one.
        let ok = !unsafe { air_unconfirmed() } && managers::store(list, &mut Flash);
        if ok {
            unsafe { MANAGERS = *list };
        }
        ok
    }
    fn info(&self) -> [u8; 26] {
        let mut out = [0; 26];
        out[..18].copy_from_slice(&status(service::state()));
        out[18..22].copy_from_slice(&unsafe { air_uptime() }.to_be_bytes());
        let mut build = [0; 4];
        unsafe { air_build(&mut build) };
        out[22..].copy_from_slice(&build);
        out
    }
    fn memory(&self, out: &mut [u8]) -> usize {
        unsafe { air_memory(out.as_mut_ptr(), out.len()) }
    }
    fn name(&self) -> [u8; 32] {
        own_name()
    }
    fn version(&self) -> [u8; 41] {
        let mut out = [0; 41];
        unsafe { air_version(&mut out) };
        out
    }
    fn confirm(&mut self) {
        // Nothing is erased unless the previous image is sure not to return.
        if unsafe { air_unconfirmed() } {
            unsafe { air_confirm() }
            if !unsafe { air_unconfirmed() } {
                change::settle(&own_name(), &mut Flash);
            }
        }
    }
    fn change(&mut self, settings: &[u8]) -> Option<[u8; 32]> {
        // An unconfirmed image does not decide about the settings of the previous one.
        if unsafe { air_unconfirmed() } {
            return None;
        }
        let (name, public) = change::prepare(&own_name(), settings, &mut Flash)?;
        unsafe { air_ota_expect(&name) };
        Some(public)
    }
    fn network(&mut self, credentials: &[u8]) -> bool {
        networks::store(credentials, &mut Flash)
    }
    fn route(&mut self, request: &[u8], out: &mut [u8]) -> usize {
        service::route(request, !unsafe { air_unconfirmed() }, out)
    }
    fn ota_begin(&mut self, size: u32) -> bool {
        unsafe { air_ota_begin(size) }
    }
    fn ota_write(&mut self, data: &[u8]) -> bool {
        unsafe { air_ota_write(data.as_ptr(), data.len()) }
    }
    fn ota_finish(&mut self, complete: bool) -> bool {
        unsafe { air_ota_finish(complete) }
    }
    fn restart(&mut self) {
        // Time for the answer to leave
        unsafe { air_sleep(1000) };
        unsafe { air_restart() }
    }
}

/// The test service. It listens on the tunnel address only, one client at a
/// time. The packet filter of the VPN service decides who reaches it.
#[unsafe(no_mangle)]
extern "C" fn air_server() -> ! {
    static mut BUF: [u8; 1400] = [0; 1400];
    let buf = unsafe { &mut *core::ptr::addr_of_mut!(BUF) };
    loop {
        let ip = service::ip();
        let listener = if ip == 0 {
            -1
        } else {
            unsafe { air_listen(ip, PORT) }
        };
        while listener >= 0 && service::ip() == ip {
            // The listener has a receive timeout, so an address change is noticed.
            let fd = unsafe { air_accept(listener) };
            if fd >= 0 {
                serve(&mut Socket(fd), buf);
                unsafe { lwip_close(fd) };
            }
        }
        if listener >= 0 {
            unsafe { lwip_close(listener) };
        }
        unsafe { air_sleep(1000) };
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { abort() }
}

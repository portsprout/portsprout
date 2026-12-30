use super::{Request, kind, parse_wifi, priority_peer, slip};
use core::ffi::{c_int, c_void};

unsafe extern "C" {
    fn air_usb_read(buf: *mut u8, len: usize, ms: u32) -> c_int;
    fn air_usb_write(buf: *const u8, len: usize, ms: u32) -> bool;
    fn air_wifi_start(ssid: *const u8, ssid_len: usize, pass: *const u8, pass_len: usize) -> bool;
    fn air_wifi_up() -> bool;
    fn air_rssi() -> c_int;
    fn air_saved(buf: *mut u8, len: usize, peer: &mut u32) -> usize;
    fn air_save(buf: *const u8, len: usize, peer: u32) -> bool;
    fn air_forget();
    fn air_from_reserved_peer(fd: c_int) -> bool;
    fn air_ota_begin(size: u32) -> bool;
    fn air_ota_write(buf: *const u8, len: usize) -> bool;
    fn air_ota_finish(complete: bool) -> bool;
    fn air_confirm();
    fn air_restart();
    fn air_rollback_if_unreachable();
    fn air_uptime() -> u32;
    fn air_build(out: &mut [u8; 4]);
    fn air_uplink_start() -> bool;
    fn air_uplink_input(packet: *const u8, len: usize);
    fn air_ts_start(priority_peer: u32) -> bool;
    fn air_ts_state() -> c_int;
    fn air_ts_ip() -> u32;
    fn air_ts_url(buf: *mut u8, len: usize) -> usize;
    fn air_heap(out: &mut [u32; 3]);
    fn air_listen(ip: u32, port: u16) -> c_int;
    fn air_spawn_server();
    fn air_sleep(ms: u32);
    fn lwip_accept(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
    fn lwip_recv(fd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize;
    fn lwip_send(fd: c_int, buf: *const c_void, len: usize, flags: c_int) -> isize;
    fn lwip_close(fd: c_int) -> c_int;
    fn abort() -> !;
}

const NEEDS_LOGIN: c_int = 8;
const CONNECTED: c_int = 4;
const PORT: u16 = 7777;

fn frame(kind: u8, body: &[u8]) {
    let mut out = [0; 560];
    if let Some(n) = slip::encode(kind, body, &mut out) {
        unsafe { air_usb_write(out.as_ptr(), n, 100) };
    }
}

/// Sends one IP packet to the USB uplink. Called on the lwIP thread only.
/// A full buffer drops the packet, as a network interface would.
#[unsafe(no_mangle)]
unsafe extern "C" fn air_packet_out(packet: *const u8, len: usize) {
    static mut OUT: [u8; 3004] = [0; 3004];
    let (packet, out) = unsafe {
        (
            core::slice::from_raw_parts(packet, len),
            &mut *core::ptr::addr_of_mut!(OUT),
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
    body[1..5].copy_from_slice(&unsafe { air_ts_ip() }.to_be_bytes());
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

/// Starts Wi-Fi with an SSID and a passphrase.
fn join(credentials: &[u8]) -> Phase {
    let ok = parse_wifi(credentials)
        .is_some_and(|(s, p)| unsafe { air_wifi_start(s.as_ptr(), s.len(), p.as_ptr(), p.len()) });
    if ok { Phase::WaitWifi } else { Phase::Failed }
}

fn wipe(secret: &mut [u8]) {
    for b in secret {
        unsafe { core::ptr::write_volatile(b, 0) };
    }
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
    let mut peer = 0;
    let n = unsafe { air_saved(buf.as_mut_ptr(), buf.len(), &mut peer) };
    if n > 0 {
        phase = join(&buf[..n]);
        wipe(&mut buf);
    }
    loop {
        let n = unsafe { air_usb_read(buf.as_mut_ptr(), buf.len(), 20) }.max(0) as usize;
        let mut secret = false;
        for &b in &buf[..n] {
            let Some(received) = decoder.push(b) else {
                continue;
            };
            let (&mut kind, body) = received.split_first_mut().unwrap();
            match kind {
                kind::PACKET_IN if phase == Phase::Online => unsafe {
                    air_uplink_input(body.as_ptr(), body.len())
                },
                kind::PEER => peer = priority_peer(body),
                kind::WIFI | kind::WIFI_SAVE if phase == Phase::Unprovisioned => {
                    secret = true;
                    let save = kind == kind::WIFI_SAVE && parse_wifi(body).is_some();
                    phase = if save && !unsafe { air_save(body.as_ptr(), body.len(), peer) } {
                        Phase::Failed
                    } else {
                        join(body)
                    };
                }
                kind::FORGET => unsafe { air_forget() },
                kind::USB_UPLINK if phase == Phase::Unprovisioned => {
                    // The radio also runs without a network: it feeds the
                    // hardware random generator, and the memory use is real.
                    let ok = unsafe {
                        air_wifi_start(core::ptr::null(), 0, core::ptr::null(), 0)
                            && air_uplink_start()
                            && air_ts_start(peer)
                    };
                    phase = if ok { Phase::Online } else { Phase::Failed };
                }
                _ => {}
            }
        }
        if secret {
            decoder.wipe();
            wipe(&mut buf);
        }
        if phase == Phase::WaitWifi && unsafe { air_wifi_up() } {
            phase = if unsafe { air_ts_start(peer) } {
                Phase::Online
            } else {
                Phase::Failed
            };
        }

        // About once a second when idle, and at once when the state changes.
        idle += if n == 0 { 20 } else { 1 };
        let state = match phase {
            Phase::Online => unsafe { air_ts_state() },
            Phase::Failed => 255,
            _ => 254,
        };
        if state == last && idle < 1000 {
            continue;
        }
        idle = 0;
        unsafe { air_rollback_if_unreachable() };
        if phase == Phase::Unprovisioned {
            frame(kind::READY, b"portsprout-air 1");
        } else {
            frame(kind::STATUS, &status(state));
        }
        if state == NEEDS_LOGIN && last != state {
            let mut url = [0; 256];
            let len = unsafe { air_ts_url(url.as_mut_ptr(), url.len()) };
            if len > 0 {
                frame(kind::LOGIN_URL, &url[..len]);
            } else {
                last = -1; // not ready yet, ask again
                continue;
            }
        }
        if state == CONNECTED && !serving {
            serving = true;
            unsafe { air_spawn_server() };
        }
        last = state;
    }
}

fn read_exact(fd: c_int, buf: &mut [u8]) -> bool {
    let mut n = 0;
    while n < buf.len() {
        let got = unsafe { lwip_recv(fd, buf[n..].as_mut_ptr().cast(), buf.len() - n, 0) };
        if got <= 0 {
            return false;
        }
        n += got as usize;
    }
    true
}

fn serve(fd: c_int, buf: &mut [u8]) {
    let mut head = [0; Request::LEN];
    while read_exact(fd, &mut head) {
        match Request::parse(&head) {
            Some(Request::Source(mut left)) => {
                buf.fill(0x5a);
                while left > 0 {
                    let n = buf.len().min(left as usize);
                    let sent = unsafe { lwip_send(fd, buf.as_ptr().cast(), n, 0) };
                    if sent <= 0 {
                        return;
                    }
                    left -= sent as u32;
                }
            }
            Some(Request::Sink(total)) => {
                let mut left = total;
                while left > 0 {
                    let n = buf.len().min(left as usize);
                    let got = unsafe { lwip_recv(fd, buf.as_mut_ptr().cast(), n, 0) };
                    if got <= 0 {
                        return;
                    }
                    left -= got as u32;
                }
                let reply = total.to_be_bytes();
                if unsafe { lwip_send(fd, reply.as_ptr().cast(), 4, 0) } != 4 {
                    return;
                }
            }
            Some(Request::Info) => {
                // The reserved peer can reach a new application: keep it.
                if unsafe { air_from_reserved_peer(fd) } {
                    unsafe { air_confirm() };
                }
                let mut reply = [0; 26];
                reply[..18].copy_from_slice(&status(unsafe { air_ts_state() }));
                reply[18..22].copy_from_slice(&unsafe { air_uptime() }.to_be_bytes());
                let mut build = [0; 4];
                unsafe { air_build(&mut build) };
                reply[22..].copy_from_slice(&build);
                if unsafe { lwip_send(fd, reply.as_ptr().cast(), reply.len(), 0) } != 26 {
                    return;
                }
            }
            Some(Request::Update(size)) => {
                let ok = unsafe { air_from_reserved_peer(fd) } && update(fd, size, buf);
                unsafe { lwip_send(fd, [ok as u8].as_ptr().cast(), 1, 0) };
                if ok {
                    // Time for the answer to leave
                    unsafe { air_sleep(1000) };
                    unsafe { air_restart() };
                }
                return;
            }
            None => return,
        }
    }
}

fn update(fd: c_int, size: u32, buf: &mut [u8]) -> bool {
    if !unsafe { air_ota_begin(size) } {
        return false;
    }
    let mut left = size as usize;
    while left > 0 {
        let n = buf.len().min(left);
        let got = unsafe { lwip_recv(fd, buf.as_mut_ptr().cast(), n, 0) };
        if got <= 0 || !unsafe { air_ota_write(buf.as_ptr(), got as usize) } {
            break;
        }
        left -= got as usize;
    }
    unsafe { air_ota_finish(left == 0) }
}

/// The test service. It listens on the tailnet address only, one client at a
/// time. MicroLink's packet filter decides who reaches it.
#[unsafe(no_mangle)]
extern "C" fn air_server() -> ! {
    static mut BUF: [u8; 1400] = [0; 1400];
    let buf = unsafe { &mut *core::ptr::addr_of_mut!(BUF) };
    loop {
        let ip = unsafe { air_ts_ip() };
        let listener = if ip == 0 {
            -1
        } else {
            unsafe { air_listen(ip, PORT) }
        };
        while listener >= 0 && unsafe { air_ts_ip() } == ip {
            // The listener has a receive timeout, so an address change is noticed.
            let fd = unsafe { lwip_accept(listener, core::ptr::null_mut(), core::ptr::null_mut()) };
            if fd >= 0 {
                serve(fd, buf);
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

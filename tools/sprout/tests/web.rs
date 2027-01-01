//! `sprout web`: what the server refuses, and the page's requests against simulated
//! boards. The real program runs with a list of its own.
mod board;
mod github;
mod network;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use board::{Behaviour, SimulatedBoard};
use github::GitHub;
use network::Board;
use sprout::store::{self, Store};
use sprout::version::Build;

const NEW: [u8; 4] = [0x2c, 0x91, 0x5f, 0x7d];

struct Web {
    child: Child,
    folder: PathBuf,
    entry: PathBuf,
    host: String,
    key: String,
}

impl Web {
    /// With these boards in the list, which are called A, B and so on.
    fn start(boards: &[&str], options: &[&str]) -> Self {
        Self::with(boards, options, "", None)
    }

    /// `version`: that of the images on this computer
    fn with(boards: &[&str], options: &[&str], version: &str, github: Option<&GitHub>) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("sprout-web-{}-{n}", std::process::id()));
        board::build_images(&folder, NEW, version);
        let store = Store::at(folder.join("portsprout/devices"));
        for (address, name) in boards.iter().zip(["A", "B", "C"]) {
            let change = store.change(|all| {
                store::remember(all, address, &Build::default());
                store::rename(all, address, name).unwrap();
            });
            change.unwrap();
        }
        let alone = board::SPAWN.lock().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(["web", "--no-browser"])
            .args(options)
            .current_dir(&folder)
            .env("XDG_CONFIG_HOME", &folder)
            .env("XDG_CACHE_HOME", folder.join("cache"))
            .args(github.is_none().then_some("--offline"))
            .env("SPROUT_GITHUB", github.map_or("", |g| &g.url))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        drop(alone);
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let entry = lines.nth(2).unwrap().unwrap();
        let text = fs::read_to_string(&entry).unwrap();
        let (_, rest) = text.split_once("url=http://").unwrap();
        let (host, rest) = rest.split_once("/#").unwrap();
        let (key, _) = rest.split_once('"').unwrap();
        assert_eq!(key.len(), 64);
        assert!(host.starts_with("127.0.0.1:") && !entry.contains(key));
        Self {
            child,
            folder,
            entry: entry.into(),
            host: host.into(),
            key: key.into(),
        }
    }

    /// Status, head and body of the answer to these bytes.
    fn send(&self, bytes: &[u8]) -> (u16, String, Vec<u8>) {
        let mut c = TcpStream::connect(&self.host).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        c.write_all(bytes).unwrap();
        answer(c)
    }

    /// A head with the usual lines, except for a part that is replaced.
    fn head(&self, first: &str, length: usize, change: (&str, &str)) -> Vec<u8> {
        let (host, key) = (&self.host, &self.key);
        let text = format!(
            "{first} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nX-Sprout-Key: {key}\r\n\
             Content-Type: application/json\r\nContent-Length: {length}\r\n\r\n"
        );
        assert!(text.contains(change.0), "{}", change.0);
        text.replacen(change.0, change.1, 1).into_bytes()
    }

    fn post(&self, action: &str, body: &str) -> (u16, String) {
        let first = format!("POST /api/{action}");
        let mut bytes = self.head(&first, body.len(), ("", ""));
        bytes.extend(body.as_bytes());
        let (status, _, body) = self.send(&bytes);
        (status, String::from_utf8(body).unwrap())
    }

    fn state(&self) -> String {
        let (status, _, body) = self.send(&self.head("GET /api/state", 0, ("", "")));
        assert_eq!(status, 200);
        String::from_utf8(body).unwrap()
    }

    /// Answers a page of the guide.
    fn say(&self, page: &str, answer: &str, more: &str) -> u16 {
        let body = format!(r#"{{"page":"{page}","answer":"{answer}"{more}}}"#);
        self.post("answer", &body).0
    }

    fn until(&self, text: &str) -> String {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let state = self.state();
            if state.contains(text) {
                return state;
            }
            assert!(Instant::now() < end, "no {text} in {state}");
            sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        let pid = self.child.id().to_string();
        let _ = Command::new("kill").args(["-INT", &pid]).status();
        let ended = self.child.wait().is_ok_and(|s| s.success());
        let left = self.entry.exists();
        let _ = fs::remove_dir_all(&self.folder);
        assert!(ended && !left || std::thread::panicking());
    }
}

fn answer(mut c: TcpStream) -> (u16, String, Vec<u8>) {
    let mut all = Vec::new();
    c.read_to_end(&mut all).unwrap();
    let at = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(all[..at].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head, all[at + 4..].to_vec())
}

#[test]
fn the_page_needs_no_other_host_and_holds_no_key() {
    let web = Web::start(&[], &[]);
    let mode = fs::metadata(&web.entry).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let get = |path: &str| {
        let host = &web.host;
        web.send(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
    };
    let (status, head, page) = get("/");
    assert_eq!(status, 200);
    for line in [
        "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; ",
        "frame-ancestors 'none'",
        "X-Content-Type-Options: nosniff",
        "Referrer-Policy: no-referrer",
        "Cache-Control: no-store",
    ] {
        assert!(head.contains(line), "{line}");
    }
    assert!(!head.contains("Access-Control"));
    let page = String::from_utf8(page).unwrap();
    assert!(!page.contains(" style=") && !page.contains("<style") && !page.contains(" on"));
    let mut found = 0;
    for name in [
        "/app.js",
        "/api.js",
        "/view.js",
        "/way.js",
        "/boards.js",
        "/board.js",
        "/setup.js",
        "/versions.js",
        "/move.js",
        "/share.js",
        "/words.js",
    ] {
        let (status, _, script) = get(name);
        let script = String::from_utf8(script).unwrap();
        assert_eq!(status, 200, "{name}");
        assert!(!script.contains("innerHTML"));
        // The name of a format, a check of links, and the one link
        let known = [
            "'http://www.w3.org/2000/svg'",
            "startsWith('https://')",
            "'https://login.tailscale.com/admin/machines'",
        ];
        let others = known.iter().fold(script.clone(), |s, k| s.replace(k, ""));
        assert!(!others.contains("://"), "{name}");
        found += script.matches("fetch(").count();
    }
    // One module talks to the server.
    assert_eq!(found, 1);
    for name in ["/sans.ttf", "/OFL-SpaceGrotesk.txt", "/OFL-DMMono.txt"] {
        assert_eq!(get(name).0, 200, "{name}");
    }
    for path in [
        "/x",
        "/../Cargo.toml",
        "//",
        "/app.js?x",
        "http://example.com/",
    ] {
        assert_eq!(get(path).0, 404, "{path}");
    }
    assert_eq!(get("/api/state").0, 403);
}

#[test]
fn a_request_has_to_come_from_the_page() {
    let web = Web::start(&[], &[]);
    let port = web.host.split_once(':').unwrap().1;
    let host = format!("Host: {}", web.host);
    let origin = format!("Origin: http://{}", web.host);
    let key = format!("X-Sprout-Key: {}", web.key);
    let first = web.key.starts_with('0');
    let near = format!(
        "X-Sprout-Key: {}{}",
        if first { "1" } else { "0" },
        &web.key[1..]
    );
    let get = |change: (&str, &str)| web.send(&web.head("GET /api/state", 0, change)).0;
    let post = |change: (&str, &str)| {
        let bytes = [web.head("POST /api/add", 2, change), b"{}".to_vec()].concat();
        web.send(&bytes).0
    };
    assert_eq!((get(("", "")), post(("", ""))), (200, 400));
    for wrong in [
        "example.com",
        "127.0.0.1",
        "127.0.0.1:1",
        &format!("localhost:{port}"),
        &format!("example.com:{port}"),
        &format!("127.0.0.1.example.com:{port}"),
    ] {
        let (a, b) = (format!("Host: {wrong}"), format!("Origin: http://{wrong}"));
        assert_eq!((get((&host, &a)), post((&host, &a))), (403, 403), "{a}");
        assert_eq!((get((&origin, &b)), post((&origin, &b))), (403, 403), "{b}");
    }
    let secure = format!("Origin: https://{}", web.host);
    for (part, wrong, status) in [
        (&host[..], "X: x", 403),
        (&origin, "Origin: null", 403),
        (&origin, &secure, 403),
        (&key, "X: x", 403),
        (&key, "X-Sprout-Key:", 403),
        (&key, &near, 403),
        (&key, &format!("{key}0"), 403),
        (&key, &format!("{key}\r\n{key}"), 400),
    ] {
        assert_eq!((get((part, wrong)), post((part, wrong))), (status, status));
    }
    // A script of another page can send these without a question to the server.
    assert_eq!(post((&origin, "X: x")), 403);
    for kind in [
        "text/plain",
        "application/x-www-form-urlencoded",
        "application/json;a",
    ] {
        assert_eq!(post(("application/json", kind)), 415, "{kind}");
    }
    for (method, status) in [("OPTIONS", 405), ("PUT", 405), ("HEAD", 405), ("GET", 400)] {
        assert_eq!(post(("POST", method)), status, "{method}");
    }
    assert_eq!(post(("/api/add", "/")), 405);
    assert_eq!(post(("/api/add", "/api/state")), 400);
    let refused = web.head("OPTIONS /api/add", 0, ("", ""));
    assert!(!web.send(&refused).1.contains("Access-Control"));
}

#[test]
fn requests_have_limits() {
    let web = Web::start(&[], &[]);
    let post = |change: (&str, &str)| web.send(&web.head("POST /api/add", 0, change)).0;
    assert_eq!(post(("Content-Length: 0", "X: x")), 411);
    assert_eq!(post(("Length: 0", "Length: 6291457")), 413);
    assert_eq!(post(("Length: 0", "Length: 99999999999999999999999")), 413);
    for wrong in ["-1", "+1", "0x1", "1, 1", ""] {
        assert_eq!(post(("Length: 0", &format!("Length: {wrong}"))), 400);
    }
    let chunked = "Transfer-Encoding: chunked";
    assert_eq!(post(("Content-Length: 0", chunked)), 400);
    let long = format!("X: {}\r\n", "x".repeat(40_000));
    assert_eq!(
        web.send(format!("GET / HTTP/1.1\r\n{long}").as_bytes()).0,
        431
    );
    // A second request in one connection
    let two = web.head("GET /api/state", 0, ("", "")).repeat(2);
    assert_eq!(web.send(&two).0, 400);

    // Clients that wait hold their place for ten seconds, and there are 32 places.
    let start = Instant::now();
    let slow: Vec<_> = (0..31)
        .map(|i| {
            let mut c = TcpStream::connect(&web.host).unwrap();
            let head = web.head("POST /api/add", 5, ("", ""));
            c.write_all(if i % 2 == 0 { b"GET / HT" } else { &head })
                .unwrap();
            c
        })
        .collect();
    sleep(Duration::from_millis(300));
    web.state();
    let more: Vec<_> = (0..4)
        .map(|_| TcpStream::connect(&web.host).unwrap())
        .collect();
    let refused = more.into_iter().filter_map(|mut c| {
        c.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        c.read(&mut [0]).ok()
    });
    assert_eq!(refused.collect::<Vec<_>>(), [0; 3]);
    for c in slow {
        assert_eq!(answer(c).0, 408);
    }
    let took = start.elapsed().as_secs();
    assert!((9..15).contains(&took), "{took} s");
    web.state();
}

#[test]
fn boards_are_named_added_and_forgotten() {
    let (a, _) = Board::new().play();
    let (b, _) = Board::new().play();
    let web = Web::start(&[&a], &[]);
    let state = web.until("−74 dBm");
    let runs = r#""name":"A","service":"Tailscale","build":"01010101","version":"Build 01010101""#;
    assert!(state.contains(runs));
    // Another build is there to choose, and is not an update.
    assert!(state.contains(
        r#""ready":null,"newest":null,"choices":[{"id":"local","name":"Build 2c915f7d""#
    ));
    assert!(state.contains("cannot tell which one is newer") && !state.contains("Update ready"));
    assert_eq!(web.post("update", "{}").0, 200);
    assert!(web.state().contains(r#""busy":false"#));

    let body = format!(r#"{{"address":"{a}","name":"C\u00e4bin <b>"}}"#);
    assert_eq!(web.post("rename", &body), (200, "{}".into()));
    assert!(web.state().contains("\"Cäbin <b>\""));
    let (status, text) = web.post("rename", &format!(r#"{{"address":"{a}","name":"-x"}}"#));
    assert_eq!(status, 400);
    assert_eq!(
        text,
        r#"{"error":"A name starts with a letter or a digit."}"#
    );

    assert_eq!(web.post("add", &format!(r#"{{"name":"{b}"}}"#)).0, 200);
    web.until("Portsprout Air");
    web.post("add", r#"{"name":"127.0.0.1:1"}"#);
    web.until("The board does not answer (connection refused).");

    assert_eq!(
        web.post("forget", &format!(r#"{{"address":"{a}"}}"#)).0,
        200
    );
    let list = Store::at(web.folder.join("portsprout/devices"))
        .list()
        .unwrap();
    assert_eq!(list.iter().map(|d| &d.address).collect::<Vec<_>>(), [&b]);
    for wrong in [r#"{"name":1}"#, "[]", "", r#"{"address":"x"}"#] {
        assert_eq!(web.post("rename", wrong).0, 400, "{wrong}");
    }
}

#[test]
fn the_settings_of_a_board_change_over_the_network() {
    let mine = Board {
        next: Some([7; 4]),
        managers: vec![192, 0, 2, 1],
        ..Board::new()
    };
    let (a, board) = mine.play();
    let other = Board {
        managed: false,
        signal: -60,
        ..Board::new()
    };
    let (b, _) = other.play();
    let web = Web::start(&[&a, &b], &[]);
    let ask = |address: &str, action: &str, more: &str| {
        web.post(action, &format!(r#"{{"address":"{address}"{more}}}"#))
    };
    let network = r#","name":"Example Home","passphrase":"not a secret""#;
    assert_eq!(ask(&a, "add-wifi", network), (200, "{}".into()));
    assert_eq!(
        board.lock().unwrap().network,
        b"\x0cExample Homenot a secret"
    );
    let state = web.state();
    assert!(state.contains(r#""networks":["Example Home"]"#));
    assert!(state.contains("A: Stored.") && !state.contains("not a secret"));
    for wrong in [
        "",
        r#","name":"x""#,
        r#","name":"x","passphrase":"1234567""#,
    ] {
        assert_eq!(ask(&a, "add-wifi", wrong).0, 400, "{wrong}");
    }

    let list = |text: &str| (200, format!(r#"{{"managers":["{text}"]}}"#));
    assert_eq!(ask(&a, "managers", ""), list("192.0.2.1"));
    let two = r#","list":"192.0.2.1 192.0.2.3""#;
    assert_eq!(ask(&a, "managers", two), list(r#"192.0.2.1","192.0.2.3"#));
    for wrong in ["", "x", "0.0.0.0"] {
        let wrong = format!(r#","list":"{wrong}""#);
        assert_eq!(ask(&a, "managers", &wrong).0, 400, "{wrong}");
    }
    let (status, why) = ask(&b, "managers", "");
    assert!(status == 400 && why.contains("may not be one of its managers"));
    // Only boards in the list are asked.
    for action in ["managers", "add-wifi", "install"] {
        assert_eq!(ask("192.0.2.1", action, network).0, 400, "{action}");
    }

    // Only an answer of this board brings its signal.
    web.until("−74 dBm");
    let install = |image: &[u8]| {
        let file = sprout::wireguard::base64(image);
        ask(&a, "install", &format!(r#","file":"{file}""#))
    };
    let other = board::image(board::WIREGUARD, [7; 4], 80_000);
    let mut image = board::image("portsprout_air", [7; 4], 80_000);
    let (_, why) = install(&other);
    assert!(why.contains("WireGuard"), "{why}");
    image[70_000] ^= 1;
    assert_eq!(install(&image).0, 400);
    assert_eq!(ask(&a, "install", r#","file":"?""#).0, 400);
    assert!(board.lock().unwrap().image.is_empty());
    image[70_000] ^= 1;
    assert_eq!(install(&image).0, 200);
    // The file has arrived, and the board gets it after another request.
    assert!(web.until(r#""id":"file""#).contains(r#""busy":false"#));
    assert_eq!(ask(&a, "update", "").0, 400);
    assert_eq!(ask(&a, "update", r#","version":"x""#).0, 400);
    let (status, why) = ask(&a, "update", r#","version":"file""#);
    assert!(
        status == 400 && why.contains("does not say with which options"),
        "{why}"
    );
    assert!(board.lock().unwrap().image.is_empty());
    let agreed = r#","version":"file","agreed":"loss""#;
    assert_eq!(ask(&a, "update", agreed).0, 200);
    web.until(r#""build":"07070707""#);
    assert!(board.lock().unwrap().image == image);
    // An update does not touch what is stored on the board.
    let board = board.lock().unwrap();
    assert_eq!(board.network, b"\x0cExample Homenot a secret");
    assert_eq!(board.managers, [192, 0, 2, 1, 192, 0, 2, 3]);
}

#[test]
fn an_older_version_needs_a_clear_request() {
    let (a, board) = Board {
        version: Some(("0.3.0".into(), 1, 1)),
        next: Some(NEW),
        ..Board::new()
    }
    .play();
    let web = Web::with(&[&a], &[], "0.2.0", None);
    let state = web.until(r#""version":"Version 0.3.0""#);
    assert!(state.contains(r#""ready":null"#) && state.contains(r#""asks":"older loss""#));
    let ask = |agreed: &str| {
        let body = format!(r#"{{"address":"{a}","version":"local"{agreed}}}"#);
        web.post("update", &body)
    };
    for agreed in [
        "",
        r#","agreed":"""#,
        r#","agreed":"older""#,
        r#","agreed":"loss""#,
    ] {
        let (status, why) = ask(agreed);
        assert!(
            status == 400 && why.contains("It is older"),
            "{agreed}: {why}"
        );
        assert!(why.contains("takes away the route to a LAN host"), "{why}");
    }
    assert!(board.lock().unwrap().image.is_empty());
    assert_eq!(ask(r#","agreed":"older loss""#).0, 200);
    let state = web.until(r#""version":"Version 0.2.0""#);
    assert!(state.contains(r#""word":"On the board""#));
}

#[cfg(feature = "online")]
#[test]
fn a_failed_update_ends_the_series() {
    let board = |breaks| Board {
        next: Some(NEW),
        version: Some(("0.1.0".into(), 1, 0)),
        breaks,
        ..Board::new()
    };
    let (a, first) = board(None).play();
    let (b, _) = board(Some(100_000)).play();
    let (c, third) = board(None).play();
    let github = GitHub::start();
    github.publish("0.2.0", "2027-01-15", NEW, 1);
    github.list(&["0.2.0"]);
    let web = Web::with(&[&a, &b, &c], &[], "0.2.0", Some(&github));
    web.until("2027-01-15");
    let end = Instant::now() + Duration::from_secs(20);
    while web.state().matches(r#""state":"Update ready""#).count() < 3 {
        assert!(Instant::now() < end);
        sleep(Duration::from_millis(20));
    }
    assert_eq!(web.post("update", "{}").0, 200);
    assert!(web.state().contains(r#""busy":true"#));
    let forget = format!(r#"{{"address":"{a}"}}"#);
    assert_eq!(web.post("forget", &forget).0, 400);
    let state = web.until("B: The transfer stopped after");
    assert!(state.contains("The other boards were not updated."));
    let image = github.body(&github::asset("0.2.0", "portsprout_air-0.2.0.bin"));
    assert!(first.lock().unwrap().image == image);
    assert!(third.lock().unwrap().image.is_empty());
}

/// A board on USB, and a page that has started the guide with it. `known`: the list.
fn guide(flash: Vec<u8>, behaviour: Behaviour, known: &[&str]) -> (SimulatedBoard, Web) {
    // Another test answers at 127.0.0.1.
    let address = Some([127, 0, 0, if known.is_empty() { 2 } else { 1 }]);
    let board = SimulatedBoard::start(
        flash,
        Behaviour {
            address,
            ..behaviour
        },
    );
    let web = Web::start(known, &["--port", &board.path, "--no-reset"]);
    assert!(web.state().contains(r#""setup":null"#));
    assert_eq!(web.say("search", "next", ""), 400);
    assert_eq!(web.post("setup", "{}").0, 200);
    web.until("How do you want to reach it?");
    (board, web)
}

const WIFI: &str = r#","name":"example-wifi","passphrase":"not a secret","managers":"""#;

#[test]
fn a_new_board_is_set_up() {
    let behaviour = Behaviour {
        login: Duration::from_secs(1),
        ..Behaviour::default()
    };
    // It is in the list already and answers until it is installed again.
    let (_, air) = Board::new().play_at(sprout::remote::PORT).unwrap();
    let (board, web) = guide(board::blank_flash(), behaviour, &["127.0.0.1"]);
    web.until(r#""build":"01010101""#);
    air.lock().unwrap().silent = true;
    // An answer to another page and a choice that does not exist change nothing.
    web.say("review", "next", "");
    web.say("firmware", "next", r#","at":"3""#);
    web.say("firmware", "next", r#","at":"x""#);
    assert!(web.state().contains(r#""id":"firmware""#));
    web.say("firmware", "next", r#","at":"0""#);

    let long = "x".repeat(64);
    for (fields, error) in [
        (r#","name":"","passphrase":"example-1""#, "Enter the name"),
        (
            r#","name":"example-wifi","passphrase":"short-1""#,
            "at least 8",
        ),
        (r#","passphrase":"example-1","managers":"x""#, "up to four"),
        (r#","managers":"198.51.100.1""#, "not a tailnet address"),
        (&format!(r#","passphrase":"{long}""#), "too long"),
    ] {
        assert_eq!(web.say("wifi", "next", fields), 200);
        let state = web.state();
        assert!(state.contains(error), "{error}: {state}");
        assert!(!state.contains("example-1") && !state.contains("short-1"));
    }
    // An empty password keeps the last one, which is a wrong one here.
    let fields = r#","passphrase":"example-1","managers":"x""#;
    web.say("wifi", "next", fields);
    assert!(web.state().contains("Entered already"));
    web.say("wifi", "next", r#","passphrase":"","managers":"""#);
    assert!(web.state().contains("Ready to install."));
    web.say("review", "next", r#","label":"-x""#);
    assert!(
        web.state()
            .contains("A name starts with a letter or a digit.")
    );
    web.say("review", "next", r#","label":" Living room ""#);
    web.until("The board cannot join example-wifi.");
    web.say("refused", "retry", r#","passphrase":"not a secret""#);
    let state = web.until("Sign in to Tailscale.");
    assert!(state.contains(r#""link":"https://login.example.com/a/1f2e3d4c5b6a""#));
    let state = web.until("Not reachable yet.");
    assert!(state.contains("Signed in") && state.contains("Open Tailscale on this computer"));
    assert!(state.contains(r#""address":"127.0.0.1","name":"Living room""#));
    assert!(!state.contains("Living room is connected."));
    // The next answer changes it.
    air.lock().unwrap().silent = false;
    web.post("add", r#"{"name":"127.0.0.1"}"#);
    let state = web.until("Living room is connected.");
    assert!(!state.contains("example-1") && !state.contains("not a secret"));
    let flash = board.flash.lock().unwrap();
    assert!(
        flash[board::NVS..]
            .windows(12)
            .any(|w| w == b"not a secret")
    );
    drop(flash);

    // The port is free afterwards, and the board keeps its network.
    assert_eq!(web.post("leave", "{}").0, 200);
    assert!(web.state().contains(r#""setup":null"#));
    web.post("setup", "{}");
    web.until("How do you want to reach it?");
    web.say("firmware", "next", r#","at":"0""#);
    assert!(web.state().contains("Stays on example-wifi."));
}

#[test]
fn a_board_changes_to_wireguard_after_a_backup() {
    let mut flash = board::installed_flash(0, [1; 4]);
    board::put(&mut flash, board::NVS, &board::tailscale_settings());
    let (_board, web) = guide(flash.clone(), Behaviour::default(), &[]);
    web.say("firmware", "next", r#","at":"1""#);
    assert!(web.state().contains("Change to WireGuard?"));
    web.say("other service", "back", "");
    web.say("firmware", "next", r#","at":"1""#);
    web.say("other service", "change", "");

    let file = board::tunnel_file().replace('\n', "\\n");
    let wrong = file.replace("[Peer]", "PrivateKey = example-1\\n[Peer]");
    web.say("tunnel", "next", &format!(r#","file":"{wrong}""#));
    let state = web.state();
    assert!(state.contains("Remove PrivateKey") && !state.contains("example-1"));
    web.say("tunnel", "next", &format!(r#","file":"{file}""#));
    web.say("wifi", "next", WIFI);

    web.say("backup", "save", "");
    let copy = web.folder.join("backup.bin");
    let path = format!(r#","path":"{}""#, copy.display());
    web.say("backup file", "next", &path);
    let state = web.until("Replace what is on the board?");
    assert!(state.contains("Your backup can bring it back."));
    assert!(state.contains("198.51.100.2 to vpn.example.com"));
    assert!(fs::read(&copy).unwrap() == flash);
    web.say("review", "next", "");
    let state = web.until("Tell your server about it.");
    assert!(state.contains(r"[Peer]\u000aPublicKey = "));
    assert!(state.contains(r"\u000aAllowedIPs = 198.51.100.2/32"));
    let shared = sprout::wireguard::base64(&board::PRESHARED);
    let state = web.until("The server answers");
    assert!(!state.contains("Reaches it") && !state.contains(&shared));
    web.until("Turn on the WireGuard tunnel on this computer.");
}

#[test]
fn a_board_that_is_written_is_not_left_alone() {
    let behaviour = Behaviour {
        block: Duration::from_millis(100),
        dies_after: Some(5),
        ..Behaviour::default()
    };
    let (_board, web) = guide(board::blank_flash(), behaviour, &[]);
    web.say("firmware", "next", r#","at":"0""#);
    web.say("wifi", "next", WIFI);
    web.say("review", "next", "");
    web.until("Installing Portsprout.");
    assert_eq!(web.post("leave", "{}").0, 400);
    web.until("The board stopped answering");
    web.say("trouble", "next", "");
    web.until("Installing Portsprout.");
    web.say("writing", "back", "");
    assert!(web.state().contains("Stop the installation?"));
    web.say("stop", "stop", "");
    web.until("Writing stopped");
    web.say("trouble", "next", "");
    web.until("Installing Portsprout.");
    // The program ends in the middle of this, see `Web::drop`.
}

/// From GitHub to the board, there and back
#[cfg(feature = "online")]
#[test]
fn a_published_version_is_installed() {
    let github = GitHub::start();
    github.publish("0.1.0", "2027-01-15", [1; 4], 1);
    github.publish("0.2.0", "2027-02-20", [2; 4], 1);
    github.publish("0.3.0-rc.1", "2027-03-01", [3; 4], 1);
    github.list(&["0.1.0", "0.2.0", "0.3.0-rc.1"]);
    let (a, board) = Board {
        version: Some(("0.1.0".into(), 1, 0)),
        next: Some([2; 4]),
        ..Board::new()
    }
    .play();
    let web = Web::with(&[&a], &[], "0.3.0-dev", Some(&github));
    let state = web.until(r#""ready":{"id":"0.2.0","name":"Version 0.2.0","place":"2027-02-20","#);
    assert!(state.contains(r#""newest":"0.2.0""#) && state.contains(r#""state":"Update ready""#));
    let first = r#""list":[{"name":"Version 0.3.0-rc.1","date":"2027-03-01","trial":true,"services":"Tailscale, WireGuard","#;
    assert!(state.contains(first), "{state}");
    // The list and three descriptions
    assert_eq!(github.count(), 4);
    let ask = |more: &str| web.post("update", &format!(r#"{{"address":"{a}"{more}}}"#));
    assert_eq!(ask(r#","version":"0.2.0""#).0, 200);
    let state = web.until(r#""version":"Version 0.2.0""#);
    assert!(state.contains(r#""ready":null"#) && state.contains(r#""state":"Online""#));
    assert_eq!(github.count(), 5);
    assert_eq!(board.lock().unwrap().image.len(), 200_000);

    let (status, why) = ask(r#","version":"0.1.0""#);
    assert!(status == 400 && why.contains("It is older"));
    // The file on GitHub is another one by now.
    let path = github::asset("0.1.0", "portsprout_air-0.1.0.bin");
    let good = github.body(&path);
    github.answer(&path, github::Answer::Body(vec![0; good.len()]));
    assert_eq!(ask(r#","version":"0.1.0","agreed":"older""#).0, 200);
    web.until("arrived damaged");
    // The board answers as before, and the reason stays on the page.
    let state = web.until(r#""state":"Online""#);
    assert!(state.contains("arrived damaged") && state.contains(r#""version":"Version 0.2.0""#));
    assert_eq!(board.lock().unwrap().build, [2; 4]);
    github.answer(&path, github::Answer::Body(good));
    assert_eq!(ask(r#","version":"0.1.0","agreed":"older""#).0, 200);
    web.until(r#""version":"Version 0.1.0""#);
}

/// The page shows a change before the board gets it, unless it takes something away.
#[test]
fn a_service_is_shared_only_after_agreement() {
    let shares = || Board {
        version: Some(("0.2.0".into(), 1, 8)),
        route: Some(network::Route::new()),
        ..Board::new()
    };
    let ((a, board), (b, _)) = (shares().play(), Board::new().play());
    let web = Web::start(&[&a, &b], &[]);
    let state = web.until(r#""shares":true"#);
    assert_eq!(state.matches(r#""shares":true"#).count(), 1);
    let ask = |action: &str, more: &str| {
        let body = format!(r#"{{"address":"{a}"{more}}}"#);
        web.post(action, &body)
    };
    let stored = || board.lock().unwrap().route.as_ref().unwrap().record.len() > 4;
    let host = std::net::Ipv4Addr::new(10, 0, 0, 20);
    let allow = |port: &str| {
        let more = format!(r#","do":"allow","host":"{host}","port":"{port}","name":"Web""#);
        ask("share", &more)
    };
    let id = || {
        let (status, text) = ask("plan", "");
        assert_eq!(status, 200, "{text}");
        text.split('"').nth(3).unwrap().to_owned()
    };
    let agree = |id: &str| ask("agree", &format!(r#","id":"{id}""#));

    assert!(ask("access", "").1.contains(r#""word":"None""#));
    assert_eq!(ask("plan", "").0, 400);
    for bad in ["", "0", "80=x", "80, 443", "80-90"] {
        assert_eq!(allow(bad).0, 400, "{bad}");
    }
    for bad in [
        "",
        r#","do":"open""#,
        r#","do":"allow","host":"x","port":"80""#,
    ] {
        assert_eq!(ask("share", bad).0, 400, "{bad}");
    }
    assert_eq!(allow("80").1, r#"{"asks":true}"#);
    let first = id();
    assert_eq!(allow("443").0, 200);
    let second = id();
    // Only the change that was shown last, and only for its board
    assert!(!stored() && first != second);
    for wrong in ["", &first] {
        assert_eq!(agree(wrong).0, 400);
    }
    let other = format!(r#"{{"address":"{b}","id":"{second}"}}"#);
    assert_eq!(web.post("agree", &other).0, 400);
    assert!(!stored());
    // The board refuses it, and the question stays.
    board.lock().unwrap().route.as_mut().unwrap().refuses = 14;
    let (status, why) = agree(&second);
    assert!(status == 400 && why.contains("Only the command"), "{why}");
    board.lock().unwrap().route.as_mut().unwrap().refuses = 0;
    let (status, why) = agree(&second);
    assert_eq!(status, 200, "{why}");
    let (_, now) = ask("access", "");
    assert!(now.contains(r#""word":"Open""#) && now.contains("Nothing has come from"));
    assert!(now.contains(r#""id":"tcp:443""#) && !now.contains(r#""id":"tcp:80""#));
    assert_eq!(agree(&second).0, 400);

    // Less access holds at once. More needs an answer again.
    let one = r#","do":"disable","service":"tcp:443""#;
    let now = ask("share", one).1;
    assert!(now.contains(r#""word":"Turned off""#), "{now}");
    assert_eq!(ask("access", "").1, now);
    let (_, asks) = ask("share", r#","do":"on""#);
    assert_eq!(asks, r#"{"asks":true}"#);
    assert!(ask("access", "").1.contains(r#""word":"Turned off""#));
    assert_eq!(ask("share", r#","do":"clear""#).1, r#"{"asks":true}"#);
    assert_eq!(agree(&id()).0, 200);
    assert!(!stored());
}

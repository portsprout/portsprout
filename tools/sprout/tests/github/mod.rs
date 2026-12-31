//! A server on this computer that plays GitHub, with the releases that a test publishes.
#![allow(dead_code)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use sha2::{Digest, Sha256};

use crate::board::{WIREGUARD, image, versioned};

pub const LIST: &str = "/api.github.com/repos/portsprout/portsprout/releases?per_page=50";

#[derive(Clone)]
pub enum Answer {
    Body(Vec<u8>),
    /// A status with further lines of the head
    Status(u16, String),
}

pub struct GitHub {
    pub url: String,
    pub answers: Mutex<HashMap<String, Answer>>,
    /// The heads of all requests
    pub asked: Mutex<Vec<String>>,
}

pub fn asset(version: &str, file: &str) -> String {
    format!("/github.com/portsprout/portsprout/releases/download/v{version}/{file}")
}

fn hash(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl GitHub {
    pub fn start() -> Arc<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let github = Arc::new(Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            answers: Mutex::default(),
            asked: Mutex::default(),
        });
        github.list(&[]);
        thread::spawn({
            let github = github.clone();
            move || {
                for c in listener.incoming() {
                    let github = github.clone();
                    thread::spawn(move || github.serve(&mut c.unwrap()));
                }
            }
        });
        github
    }

    fn serve(&self, c: &mut TcpStream) -> Option<()> {
        // The client may use the connection again.
        loop {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut b = [0];
                c.read_exact(&mut b).ok()?;
                head.push(b[0]);
            }
            let head = String::from_utf8(head).unwrap();
            let path = head.split(' ').nth(1).unwrap().to_owned();
            self.asked.lock().unwrap().push(head);
            let answer = self.answers.lock().unwrap().get(&path).cloned();
            let (status, more, body) = match answer {
                Some(Answer::Body(b)) => (200, String::new(), b),
                Some(Answer::Status(n, more)) => (n, more, Vec::new()),
                None => (404, String::new(), Vec::new()),
            };
            let length = body.len();
            let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}\r\n{more}\r\n");
            c.write_all(head.as_bytes()).ok()?;
            c.write_all(&body).ok()?;
        }
    }

    pub fn answer(&self, path: &str, answer: Answer) {
        self.answers.lock().unwrap().insert(path.into(), answer);
    }

    pub fn body(&self, path: &str) -> Vec<u8> {
        match &self.answers.lock().unwrap()[path] {
            Answer::Body(b) => b.clone(),
            Answer::Status(..) => panic!("{path} has no body"),
        }
    }

    /// Takes these versions into the list, whatever their files say.
    pub fn list(&self, versions: &[&str]) {
        let mut text = String::new();
        for v in versions {
            let main = self.body(&asset(v, "release.json"));
            let comma = if text.is_empty() { "" } else { "," };
            let mut more = String::new();
            for name in ["release.json.minisig", "release.json.minisig2"] {
                if self.answers.lock().unwrap().contains_key(&asset(v, name)) {
                    let _ = write!(more, r#",{{"name":"{name}"}}"#);
                }
            }
            let _ = write!(
                text,
                r#"{comma}{{"tag_name":"v{v}","draft":false,"prerelease":{},"more":[{{}}],
                "assets":[{{"name":"other.bin","size":1}},{{"name":"release.json","size":{},
                "digest":"sha256:{}"}}{more}]}}"#,
                v.contains('-'),
                main.len(),
                hash(&main),
            );
        }
        self.answer(LIST, Answer::Body(format!("[{text}]").into_bytes()));
    }

    /// A release with an image of both services. `list` makes it visible.
    pub fn publish(&self, version: &str, date: &str, build: [u8; 4], security: u32) {
        let mut images = String::new();
        for project in ["portsprout_air", WIREGUARD] {
            let data = versioned(image(project, build, 200_000), version, security, 0);
            let file = format!("{project}-{version}.bin");
            let id: String = build.iter().map(|b| format!("{b:02x}")).collect();
            let comma = if images.is_empty() { "" } else { "," };
            let _ = write!(
                images,
                r#"{comma}{{"service":"{project}","build":"{id}","security":{security},"options":0,"later":true,
                "image":{{"file":"{file}","size":{},"sha256":"{}"}}}}"#,
                data.len(),
                hash(&data),
            );
            self.answer(&asset(version, &file), Answer::Body(data));
        }
        let main = format!(
            r#"{{"format":1,"product":"portsprout-air","version":"{version}","date":"{date}","notes":"x","images":[{images}]}}"#
        );
        self.answer(
            &asset(version, "release.json"),
            Answer::Body(main.into_bytes()),
        );
    }

    /// Changes the text of `release.json` and lists the versions again.
    pub fn change(&self, version: &str, old: &str, new: &str, versions: &[&str]) {
        let path = asset(version, "release.json");
        let text = String::from_utf8(self.body(&path)).unwrap();
        assert!(text.contains(old), "{old}");
        self.answer(&path, Answer::Body(text.replacen(old, new, 1).into_bytes()));
        self.list(versions);
    }

    pub fn count(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

//! The published versions, from a server that plays GitHub.
mod board;
mod github;

use std::fs::{self, File};
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use github::{Answer, GitHub, LIST, asset};
use sprout::github::Releases;
use sprout::releases::{self, Catalog};
use sprout::signature::{self, Pair};

const A: [u8; 4] = [1; 4];
const B: [u8; 4] = [2; 4];
const AIR: &str = "portsprout_air";

/// A folder that no other test uses, and is deleted afterwards
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("sprout-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        Self(folder)
    }

    fn releases(&self, github: &GitHub, offline: bool) -> Releases {
        Releases::at(self.0.clone(), offline, Some(github.url.clone()))
    }

    /// As if the last question was so long ago.
    fn age(&self, minutes: u64) {
        let file = File::options()
            .write(true)
            .open(self.0.join("tried"))
            .unwrap();
        let time = SystemTime::now() - Duration::from_secs(minutes * 60);
        file.set_modified(time).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn two_versions() -> Arc<GitHub> {
    let github = GitHub::start();
    github.publish("0.1.0", "2027-01-15", A, 1);
    github.publish("0.2.0", "2027-02-20", B, 1);
    // The order of GitHub is by time.
    github.list(&["0.1.0", "0.2.0"]);
    github
}

fn versions(c: &Catalog) -> Vec<&str> {
    let air = c.images.iter().filter(|p| p.service.project == AIR);
    air.map(|p| &p.version[..]).collect()
}

fn problem(c: &Catalog) -> &str {
    c.problem.as_deref().unwrap_or_default()
}

#[test]
fn versions_are_listed_loaded_and_kept() {
    let (github, folder) = (two_versions(), Folder::new("kept"));
    let releases = folder.releases(&github, false);
    assert_eq!(releases.known(), Catalog::default());
    assert_eq!(github.count(), 0);
    let c = releases.look(false);
    assert_eq!((versions(&c), problem(&c)), (vec!["0.2.0", "0.1.0"], ""));
    assert_eq!(c.newest(AIR), Some("0.2.0"));
    let newest = &c.images[0];
    assert_eq!(
        (&newest.date[..], &newest.build[..]),
        ("2027-02-20", "02020202")
    );
    let page = "https://github.com/portsprout/portsprout/releases/tag/v0.2.0";
    assert_eq!(newest.page(), page);
    // The list and one description for each version, and nothing about this computer
    assert_eq!(github.count(), 3);
    for head in github.asked.lock().unwrap().iter() {
        let lines = head.lines().skip(1).filter(|l| !l.is_empty());
        for line in lines {
            let (name, value) = line.split_once(": ").unwrap();
            match &name.to_lowercase()[..] {
                "host" => assert!(github.url.ends_with(value)),
                "user-agent" => assert_eq!(value, "sprout"),
                "accept" => assert_eq!(value, "*/*"),
                _ => panic!("{line}"),
            }
        }
    }

    let release = releases.image(newest).unwrap();
    assert_eq!(
        (&release.version[..], &release.build[..]),
        ("0.2.0", "02020202")
    );
    let path = folder.0.join("0.2.0/portsprout_air-0.2.0.bin");
    let mode = |p: &PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&path), mode(&folder.0)), (0o600, 0o700));
    releases.image(newest).unwrap();
    assert_eq!(github.count(), 4);
    // What lies in the cache is checked again.
    let mut changed = fs::read(&path).unwrap();
    changed[100_000] ^= 1;
    fs::write(&path, changed).unwrap();
    releases.image(newest).unwrap();
    assert_eq!(github.count(), 5);

    // Without the network everything that is here still works.
    let offline = folder.releases(&github, true);
    let c = offline.look(true);
    assert!(c.offline && versions(&c) == ["0.2.0", "0.1.0"]);
    offline.image(&c.images[0]).unwrap();
    let older = c.images.iter().find(|p| p.version == "0.1.0").unwrap();
    assert!(offline.image(older).err().unwrap().contains("--offline"));
    fs::write(folder.0.join("0.1.0/release.json"), "{}").unwrap();
    let c = offline.known();
    assert_eq!(
        (versions(&c), problem(&c)),
        (vec!["0.2.0"], "Version 0.1.0 could not be read.")
    );
    assert_eq!(github.count(), 5);
}

#[test]
fn github_is_not_asked_often() {
    let (github, folder) = (two_versions(), Folder::new("often"));
    let releases = folder.releases(&github, false);
    // `now`: a person asks. How long ago the last question was, and whether there is another
    releases.look(false);
    for (minutes, now, asks) in [
        (0, false, false),
        (0, true, false),
        (2, true, true),
        (59, false, false),
        (61, false, true),
    ] {
        folder.age(minutes);
        let before = github.count();
        releases.look(now);
        // Only the list. The descriptions are here.
        assert_eq!(
            github.count() - before,
            usize::from(asks),
            "{minutes} {now}"
        );
    }
    let limit = Answer::Status(403, "x-ratelimit-remaining: 0\r\n".into());
    github.answer(LIST, limit);
    folder.age(61);
    let c = releases.look(false);
    assert!(problem(&c).contains("no more requests"));
    assert_eq!(versions(&c), ["0.2.0", "0.1.0"]);
    for (minutes, asks) in [(1, false), (9, false), (11, true)] {
        folder.age(minutes);
        let before = github.count();
        assert!(!problem(&releases.look(false)).is_empty());
        assert_eq!(github.count() - before, usize::from(asks), "{minutes}");
    }
    // A good answer clears it.
    github.list(&["0.1.0", "0.2.0"]);
    folder.age(11);
    assert_eq!(problem(&releases.look(false)), "");
}

#[test]
fn only_pre_releases_or_nothing() {
    let (github, folder) = (GitHub::start(), Folder::new("none"));
    let releases = folder.releases(&github, false);
    let c = releases.look(true);
    assert!(c.images.is_empty() && c.problem.is_none() && c.checked.is_some());
    github.publish("0.2.0-rc.1", "2027-02-20", A, 1);
    github.publish("0.2.0-rc.2", "2027-02-21", B, 1);
    github.list(&["0.2.0-rc.1", "0.2.0-rc.2"]);
    folder.age(2);
    let c = releases.look(true);
    assert_eq!(versions(&c), ["0.2.0-rc.2", "0.2.0-rc.1"]);
    assert!(c.newest(AIR).is_none() && c.images.iter().all(|p| p.is_trial()));
}

#[test]
fn a_file_that_differs_is_not_used() {
    let (github, folder) = (two_versions(), Folder::new("differs"));
    let releases = folder.releases(&github, false);
    let c = releases.look(true);
    let newest = &c.images[0];
    let path = asset("0.2.0", &newest.file);
    let good = github.body(&path);
    let mut wrong = good.clone();
    wrong[100_000] ^= 1;
    let longer = [&good[..], b"x"].concat();
    let endless = vec![0; 3 << 20];
    for (body, why) in [
        (wrong, "arrived damaged"),
        (good[..1000].to_vec(), "arrived damaged"),
        (longer, "more than the release describes"),
        (endless, "more than the release describes"),
    ] {
        github.answer(&path, Answer::Body(body));
        let refused = releases.image(newest).err().unwrap();
        assert!(refused.contains(why), "{refused}");
    }
    for (answer, why) in [
        (Answer::Status(404, String::new()), "the error 404"),
        (Answer::Status(429, String::new()), "no more requests"),
    ] {
        github.answer(&path, answer);
        assert!(releases.image(newest).err().unwrap().contains(why));
    }
    let left = fs::read_dir(folder.0.join("0.2.0")).unwrap();
    assert_eq!(left.count(), 1);

    // The file is the described one, and says something else about itself.
    for (old, new) in [
        (r#""build":"02020202""#, r#""build":"03030303""#),
        (r#""security":1"#, r#""security":2"#),
        (
            r#""service":"portsprout_air""#,
            r#""service":"portsprout_air_wireguard""#,
        ),
    ] {
        let github = two_versions();
        github.change("0.2.0", old, new, &["0.2.0"]);
        let folder = Folder::new("says");
        let releases = folder.releases(&github, false);
        let c = releases.look(true);
        let refused = releases.image(&c.images[0]).err().unwrap();
        assert!(
            refused.contains("not the one that the release describes"),
            "{refused}"
        );
    }
    let github = two_versions();
    let folder = Folder::new("older");
    let other = github.body(&asset("0.2.0", "release.json"));
    let other = String::from_utf8(other)
        .unwrap()
        .replace(r#""version":"0.2.0""#, r#""version":"0.3.0""#);
    github.answer(
        &asset("0.3.0", "release.json"),
        Answer::Body(other.into_bytes()),
    );
    let old = github.body(&path);
    github.answer(
        &asset("0.3.0", "portsprout_air-0.2.0.bin"),
        Answer::Body(old),
    );
    github.list(&["0.3.0"]);
    let releases = folder.releases(&github, false);
    let c = releases.look(true);
    assert_eq!(c.newest(AIR), Some("0.3.0"));
    assert!(releases.image(&c.images[0]).is_err());
}

#[test]
fn redirects_stay_with_github() {
    let (github, folder) = (two_versions(), Folder::new("redirects"));
    let releases = folder.releases(&github, false);
    let c = releases.look(true);
    let newest = &c.images[0];
    let path = asset("0.2.0", &newest.file);
    let good = github.body(&path);
    let to = |url: &str| Answer::Status(302, format!("Location: {url}\r\n"));
    let other = GitHub::start();
    other.answer("/x", Answer::Body(good.clone()));
    for url in [
        &format!("{}/x", other.url),
        "https://example.com/x",
        "http://github.com/x",
        "https://github.com.example.com/x",
        "https://github.com@example.com/x",
        "https://github.com:8443/x",
        "/x",
        "",
    ] {
        github.answer(&path, to(url));
        let refused = releases.image(newest).err().unwrap();
        assert!(refused.contains("somebody else"), "{url}: {refused}");
    }
    assert_eq!(other.count(), 0);
    github.answer(&path, to(&format!("{}{path}", github.url)));
    assert!(
        releases
            .image(newest)
            .err()
            .unwrap()
            .contains("to the next")
    );
    github.answer(
        "/release-assets.githubusercontent.com/x",
        Answer::Body(good),
    );
    let there = format!("{}/release-assets.githubusercontent.com/x", github.url);
    github.answer(&path, to(&there));
    releases.image(newest).unwrap();
}

#[test]
fn a_damaged_answer_keeps_what_is_known() {
    let (github, folder) = (two_versions(), Folder::new("damaged"));
    let releases = folder.releases(&github, false);
    releases.look(true);
    let long = [&b"["[..], &vec![b' '; 2 << 20], b"]"].concat();
    let deep = b"[".repeat(100_000);
    for (list, why) in [
        (&b"<html>"[..], "does not understand"),
        (b"{\"message\":\"x\"}", "does not understand"),
        (b"[{", "does not understand"),
        (&deep, "does not understand"),
        (&long, "more than"),
    ] {
        github.answer(LIST, Answer::Body(list.to_vec()));
        folder.age(2);
        let c = releases.look(true);
        assert!(problem(&c).contains(why), "{}", problem(&c));
        assert_eq!(versions(&c), ["0.2.0", "0.1.0"]);
    }
    // No network
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap();
    let alone = Releases::at(folder.0.clone(), false, Some(format!("http://{port}")));
    folder.age(2);
    let c = alone.look(true);
    assert!(
        problem(&c).contains("GitHub was not reached"),
        "{}",
        problem(&c)
    );
    assert_eq!(versions(&c), ["0.2.0", "0.1.0"]);
}

/// One release that is wrong or too new does not hide the others.
#[test]
fn a_strange_release_is_left_out() {
    for (old, new, why) in [
        (
            r#""format":1"#,
            r#""format":2"#,
            "Version 0.2.0 needs a newer sprout.",
        ),
        (r#""format":1"#, r#""format":"1""#, "damaged"),
        (r#""version":"0.2.0""#, r#""version":"0.3.0""#, "damaged"),
        (r#""portsprout-air""#, r#""portsprout-key""#, "damaged"),
        ("2027-02-20", "<b>soon</b>", "damaged"),
        ("portsprout_air-0.2.0.bin", "../../x", "damaged"),
        ("portsprout_air-0.2.0.bin", ".x", "damaged"),
        ("portsprout_air-0.2.0.bin", "release.json", "damaged"),
        (r#""size":200"#, r#""size":99999200"#, "damaged"),
        (r#""security":1"#, r#""security":-1"#, "damaged"),
        (r#""sha256":""#, r#""sha256":"x"#, "damaged"),
        (r#"{"format""#, r#"{format"#, "damaged"),
    ] {
        let (github, folder) = (two_versions(), Folder::new("strange"));
        github.change("0.2.0", old, new, &["0.1.0", "0.2.0"]);
        let c = folder.releases(&github, false).look(true);
        assert_eq!(versions(&c), ["0.1.0"], "{new}");
        assert!(problem(&c).contains(why), "{new}: {}", problem(&c));
    }
    // A service of a later time, a draft, a tag of something else, and a changed description
    let (github, folder) = (two_versions(), Folder::new("later"));
    github.change(
        "0.2.0",
        r#""portsprout_air""#,
        r#""portsprout_air_later""#,
        &["0.1.0", "0.2.0"],
    );
    let list = String::from_utf8(github.body(LIST)).unwrap();
    let list = list.trim_end_matches(']');
    let more = r#"{"tag_name":"v0.4.0","draft":true,"assets":[{"name":"release.json"}]},
        {"tag_name":"v0.6.0-dev","draft":false,"assets":[{"name":"release.json"}]},
        {"tag_name":"../../x","draft":false,"assets":[{"name":"release.json"}]},
        {"tag_name":"v0.5.0","draft":false,"assets":[]},{"tag_name":7},7"#;
    github.answer(LIST, Answer::Body(format!("{list},{more}]").into_bytes()));
    let c = folder.releases(&github, false).look(true);
    assert_eq!((versions(&c), problem(&c)), (vec!["0.1.0"], ""));
    assert_eq!(c.images[0].service.name, "WireGuard");
    let main = asset("0.2.0", "release.json");
    let other = github.body(&main).repeat(2);
    github.answer(&main, Answer::Body(other));
    fs::remove_dir_all(folder.0.join("0.2.0")).unwrap();
    folder.age(2);
    let c = folder.releases(&github, false).look(true);
    assert_eq!(problem(&c), "The description of version 0.2.0 is damaged.");
    assert_eq!(versions(&c), ["0.1.0"]);
}

/// With keys of the project a release has to be signed, on the way and in the cache.
#[test]
fn only_signed_releases_are_offered() {
    let example = |name: &str| fs::read(format!("../release/examples/{name}")).unwrap();
    let keys = String::from_utf8(example("signatures/keys.json")).unwrap();
    let trusted = signature::pairs(&keys).unwrap();
    let (github, folder) = (GitHub::start(), Folder::new("signed"));
    let put = |file: &str, name: &str| {
        github.answer(&asset("0.2.0", file), Answer::Body(example(name)));
    };
    let look = |trusted: &[Pair]| {
        let _ = fs::remove_file(folder.0.join("tried"));
        let releases = folder.releases(&github, false).trusting(trusted.to_vec());
        releases.look(true)
    };
    let refused = |trusted: &[Pair], why: &str| {
        let c = look(trusted);
        assert!(c.images.is_empty(), "{why}");
        assert!(problem(&c).contains(why), "{}", problem(&c));
    };
    github.publish("0.1.0", "2027-01-15", A, 1);
    put("release.json", "release.json");
    github.list(&["0.1.0", "0.2.0"]);
    // This is how it is until the project has keys.
    assert_eq!(versions(&look(&[])), ["0.2.0", "0.1.0"]);
    // Nothing is signed yet.
    refused(&trusted, "Version 0.2.0 is not signed.");

    put("release.json.minisig", "signatures/first.minisig");
    put("release.json.minisig2", "signatures/second.minisig2");
    github.list(&["0.2.0"]);
    refused(&trusted, "does not match its signature");
    put("release.json.minisig2", "signatures/first.minisig2");
    refused(&trusted[1..], "keys that this sprout does not know");
    let c = look(&trusted);
    assert_eq!((versions(&c), problem(&c)), (vec!["0.2.0"], ""));

    // What came before the keys costs neither a message nor a request. Something newer does.
    github.list(&["0.1.0", "0.2.0"]);
    let before = github.count();
    let c = look(&trusted);
    assert_eq!((versions(&c), problem(&c)), (vec!["0.2.0"], ""));
    assert_eq!(github.count(), before + 1);
    github.publish("0.3.0", "2027-03-01", A, 1);
    github.list(&["0.1.0", "0.2.0", "0.3.0"]);
    let c = look(&trusted);
    assert_eq!(versions(&c), ["0.2.0"]);
    assert!(problem(&c).contains("Version 0.3.0 is not signed."));
    github.list(&["0.2.0"]);

    // The signatures are kept, and what lies in the cache is checked again without the network.
    let offline = folder.releases(&github, true).trusting(trusted.clone());
    assert_eq!(versions(&offline.known()), ["0.2.0"]);
    let before = github.count();
    look(&trusted);
    assert_eq!(github.count(), before + 1);
    let path = folder.0.join("0.2.0/release.json.minisig2");
    fs::write(&path, example("signatures/second.minisig2")).unwrap();
    let c = offline.known();
    assert!(c.images.is_empty() && problem(&c).contains("does not match"));
    fs::remove_file(&path).unwrap();
    assert!(problem(&offline.known()).contains("could not be read"));
    // It is loaded again.
    assert_eq!(versions(&look(&trusted)), ["0.2.0"]);

    // Who can publish can also change the digest that GitHub gives.
    github.change("0.2.0", r#""security": 1"#, r#""security": 2"#, &["0.2.0"]);
    refused(&trusted, "does not match its signature");
    assert_eq!(versions(&look(&[])), ["0.2.0"]);
}

/// The examples are shared with the tool that makes releases and the installer page.
#[test]
fn the_description_is_read_as_it_is_written() {
    let text = include_str!("../../release/examples/release.json");
    let images = releases::images(text.as_bytes(), "0.2.0").unwrap();
    let found: Vec<_> = images
        .iter()
        .map(|p| (p.about().project, p.options))
        .collect();
    let want = [(AIR, 8), (board::WIREGUARD, 0)].map(|(p, o)| (p.to_owned(), o));
    assert_eq!(found, want);
    assert_eq!((images[0].security, images[0].size), (1, 1344));
    let without = text.replacen("\"options\": 8,", "", 1);
    assert!(releases::images(without.as_bytes(), "0.2.0").is_err());

    let versions: serde_json::Value =
        serde_json::from_str(include_str!("../../release/examples/versions.json")).unwrap();
    let list = |name: &str| versions[name].as_array().unwrap().iter();
    let names = |kinds: &[&str]| -> String {
        let all = kinds.iter().flat_map(|k| list(k));
        let release = |tag: &serde_json::Value| {
            serde_json::json!({"tag_name": format!("v{}", tag.as_str().unwrap()), "draft": false,
                               "assets": [{"name": "release.json"}]})
        };
        serde_json::to_string(&all.map(release).collect::<Vec<_>>()).unwrap()
    };
    let read = |text: String| -> Vec<String> {
        let all = releases::listed(text.as_bytes()).unwrap();
        all.into_iter().map(|l| l.version).collect()
    };
    let newest_first: Vec<_> = list("releases")
        .rev()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(read(names(&["releases"])), newest_first);
    assert!(read(names(&["local", "refused"])).is_empty());
}

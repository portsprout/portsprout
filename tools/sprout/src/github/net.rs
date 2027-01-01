//! Requests to GitHub, and to nobody else.
use std::io::Read;
use std::time::Duration;

use ureq::Agent;
use ureq::http::Uri;

use super::Releases;

const REDIRECTS: usize = 4;

impl Releases {
    /// The bytes at an address of GitHub, `most` at the most
    pub(super) fn get(&self, url: &str, most: usize) -> Result<Vec<u8>, String> {
        let agent: Agent = Agent::config_builder()
            .user_agent("sprout")
            .http_status_as_error(false)
            // Every address is looked at first, see `allowed`.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(180)))
            .build()
            .into();
        let mut url = match &self.instead {
            Some(server) => format!("{server}/{}", url.trim_start_matches("https://")),
            None => url.to_owned(),
        };
        for _ in 0..=REDIRECTS {
            if !self.allowed(&url) {
                return Err(
                    "GitHub led to an address of somebody else. Nothing was loaded.".into(),
                );
            }
            let mut answer = agent.get(&url).call().map_err(unreachable)?;
            let status = answer.status().as_u16();
            let head = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok());
            match status {
                200 => {}
                301 | 302 | 303 | 307 | 308 => {
                    url = head("location").unwrap_or_default().to_owned();
                    continue;
                }
                403 | 429 => {
                    return Err(
                        "GitHub answers no more requests from here for the moment. It \
                                counts them by network address. Try again in an hour."
                            .into(),
                    );
                }
                n => return Err(format!("GitHub answered with the error {n}.")),
            }
            let mut body = Vec::new();
            let mut reader = answer.body_mut().as_reader().take(most as u64 + 1);
            reader
                .read_to_end(&mut body)
                .map_err(|_| "The connection to GitHub broke off.")?;
            if body.len() > most {
                return Err("GitHub sent more than the release describes.".into());
            }
            return Ok(body);
        }
        Err("GitHub led from one address to the next.".into())
    }

    /// Encrypted, and a host of GitHub
    fn allowed(&self, url: &str) -> bool {
        if self
            .instead
            .as_ref()
            .is_some_and(|i| url.starts_with(&format!("{i}/")))
        {
            return true;
        }
        let Ok(uri) = url.parse::<Uri>() else {
            return false;
        };
        let host = uri.host().unwrap_or_default();
        let own = ["github.com", "api.github.com"].contains(&host)
            || host.ends_with(".githubusercontent.com");
        // Without a port and a user name
        own && uri.scheme_str() == Some("https") && uri.authority().is_some_and(|a| a == host)
    }
}

fn unreachable(e: ureq::Error) -> String {
    let why = match e {
        ureq::Error::Timeout(_) => "it did not answer in time",
        ureq::Error::HostNotFound => "its name was not found",
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => "the connection is not secure",
        _ => "there is no connection",
    };
    format!("GitHub was not reached, because {why}.")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn only_hosts_of_github() {
        let releases = Releases::at(PathBuf::new(), false, None);
        for good in [
            "https://api.github.com/repos/x",
            "https://github.com/x",
            "https://release-assets.githubusercontent.com/x?y=z",
        ] {
            assert!(releases.allowed(good), "{good}");
        }
        for bad in [
            "http://github.com/x",
            "https://example.github.com/x",
            "https://githubusercontent.com.example.com/x",
            "https://examplegithubusercontent.com/x",
            "https://github.com@example.com/x",
            "https://github.com:443/x",
            "http://127.0.0.1:1/x",
            "file:///x",
            "",
        ] {
            assert!(!releases.allowed(bad), "{bad}");
        }
    }
}

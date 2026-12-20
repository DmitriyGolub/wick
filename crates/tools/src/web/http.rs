//! Plain GET with redirects followed by hand, a size cap, gzip, and connections only to public
//! addresses unless the user allowed private ones.

use std::io::Read;
use std::time::Duration;

use ureq::Agent;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use super::address::{self, Address};

/// Pages larger than this are cut; the converter sees the first 5 MB.
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;
const ACCEPT: &str =
    "text/markdown, text/html;q=0.9, text/plain;q=0.8, application/json;q=0.7, */*;q=0.5";
const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (compatible; wick/",
    env!("CARGO_PKG_VERSION"),
    "; +https://github.com/DmitriyGolub/wick)"
);
const PRIVATE_HINT: &str = "private and local addresses are refused; set allow_private = true under [web] in the config to allow them";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub url: String,
    pub content_type: String,
    pub body: Vec<u8>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    Page(Response),
    /// The page moved to another site; the caller decides whether to go there.
    Moved {
        from: String,
        to: String,
    },
}

pub struct Request<'address> {
    pub address: &'address Address,
    pub timeout: Duration,
    pub follow_other_sites: bool,
}

/// An agent for pages the model names; with `allow_private` false it connects only to public
/// addresses, checked after DNS so a name cannot point it at the local network.
pub fn agent(allow_private: bool) -> Agent {
    let config = config();
    if allow_private {
        return config.new_agent();
    }
    Agent::with_parts(config, DefaultConnector::new(), PublicOnly)
}

fn config() -> Config {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10)))
        .user_agent(USER_AGENT)
        .build()
}

pub fn get(agent: &Agent, request: &Request<'_>, allow_private: bool) -> Result<Fetched, String> {
    let mut current = request.address.clone();
    for _ in 0..=MAX_REDIRECTS {
        if !allow_private && address::is_private_name(&current.host) {
            return Err(format!(
                "{} is a private address; {PRIVATE_HINT}",
                current.host
            ));
        }
        let response = agent
            .get(&current.url)
            .config()
            .timeout_global(Some(request.timeout))
            .build()
            .header("accept", ACCEPT)
            .call()
            .map_err(|error| describe(&error, &current.url, request.timeout))?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = header(&response, "location");
            let next = address::parse(&address::resolve(&current.url, &location))?;
            if !request.follow_other_sites && !address::same_site(&next.host, &current.host) {
                return Ok(Fetched::Moved {
                    from: current.url,
                    to: next.url,
                });
            }
            current = next;
            continue;
        }
        if status >= 400 {
            return Err(status_error(status, &response, &current.url));
        }
        let content_type = header(&response, "content-type");
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_BYTES + 1)
            .read_to_end(&mut body)
            .map_err(|error| format!("reading {} failed: {error}", current.url))?;
        let truncated = body.len() as u64 > MAX_BYTES;
        body.truncate(usize::try_from(MAX_BYTES).unwrap_or(usize::MAX));
        return Ok(Fetched::Page(Response {
            url: current.url,
            content_type,
            body,
            truncated,
        }));
    }
    Err(format!(
        "more than {MAX_REDIRECTS} redirects from {}",
        request.address.url
    ))
}

fn header(response: &ureq::http::Response<ureq::Body>, name: &str) -> String {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn status_error(status: u16, response: &ureq::http::Response<ureq::Body>, url: &str) -> String {
    let challenge = header(response, "cf-mitigated") == "challenge";
    let hint = match status {
        _ if challenge => "; the site shows a bot check that wick does not pass",
        401 | 403 => "; the page needs a login or refuses automated readers",
        404 | 410 => "; the page does not exist",
        429 => "; the site limits requests, try later",
        _ => "",
    };
    format!("HTTP {status} from {url}{hint}")
}

fn describe(error: &ureq::Error, url: &str, timeout: Duration) -> String {
    match error {
        ureq::Error::Timeout(_) => format!("{url} did not answer within {}s", timeout.as_secs()),
        ureq::Error::HostNotFound => format!("cannot find the host of {url}"),
        other => format!("cannot fetch {url}: {other}"),
    }
}

#[derive(Debug)]
struct PublicOnly;

impl Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let resolved = DefaultResolver::default().resolve(uri, config, timeout)?;
        let through_proxy = config
            .proxy()
            .is_some_and(|proxy| Some(proxy.host()) == uri.host());
        if through_proxy {
            return Ok(resolved);
        }
        let mut public = self.empty();
        for socket in resolved
            .iter()
            .filter(|socket| !address::is_private_ip(socket.ip()))
        {
            public.push(*socket);
        }
        if public.is_empty() {
            let host = uri.host().unwrap_or_default();
            return Err(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{host} points to a private address; {PRIVATE_HINT}"),
            )));
        }
        Ok(public)
    }
}

//! Web addresses: which ones may be fetched, and how links and redirects resolve against a page.

use std::fmt::Write;
use std::net::IpAddr;

use ureq::http::Uri;

/// Name endings that only make sense inside a home or company network.
const PRIVATE_SUFFIXES: &[&str] = &[".localhost", ".local", ".internal", ".lan", ".home.arpa"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub url: String,
    pub host: String,
}

/// Checks an address the model gave: http or https, no user name or password, no fragment.
pub fn parse(raw: &str) -> Result<Address, String> {
    let without_fragment = raw.trim().split('#').next().unwrap_or_default();
    let scheme = has_scheme(without_fragment)
        .then(|| without_fragment.split(':').next())
        .flatten()
        .map(str::to_ascii_lowercase);
    match scheme.as_deref() {
        Some("http" | "https") => {}
        Some(other) if !without_fragment.contains("://") || other.contains('.') => {
            return Err(format!("give a full URL starting with https://, not {raw}"));
        }
        Some(other) => {
            return Err(format!(
                "only http and https URLs can be fetched, not {other}:"
            ));
        }
        None => return Err(format!("give a full URL starting with https://, not {raw}")),
    }
    let encoded = encode_unsafe(without_fragment);
    let uri: Uri = encoded
        .parse()
        .map_err(|error| format!("not a valid URL ({error}): {raw}"))?;
    let authority = uri
        .authority()
        .map_or_default(ureq::http::uri::Authority::as_str);
    if authority.contains('@') {
        return Err("URLs with a user name or password are refused".into());
    }
    let host = uri
        .host()
        .filter(|host| !host.is_empty())
        .ok_or_else(|| format!("the URL has no host: {raw}"))?;
    Ok(Address {
        url: encoded.clone(),
        host: host.trim_matches(['[', ']']).to_ascii_lowercase(),
    })
}

/// A host that names the local machine or a private network without asking DNS.
pub fn is_private_name(host: &str) -> bool {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_private_ip(ip);
    }
    host == "localhost"
        || !host.contains('.')
        || PRIVATE_SUFFIXES.iter().any(|suffix| host.ends_with(suffix))
}

/// Loopback, private, link-local, shared, documentation and other non-public addresses.
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [first, second, third, _] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || first == 0
                || first >= 240
                || (first == 100 && (64..128).contains(&second))
                || (first == 198 && (18..20).contains(&second))
                || (first == 192 && second == 0 && third == 0)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_ip(IpAddr::V4(v4));
            }
            let segments = v6.segments();
            let embedded = |high: u16, low: u16| {
                IpAddr::V4(std::net::Ipv4Addr::from(
                    (u32::from(high) << 16) | u32::from(low),
                ))
            };
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xffc0) == 0xfec0
                || (segments[0] == 0x2001 && segments[1] == 0x0db8)
                || (segments[0] == 0x64
                    && segments[1] == 0xff9b
                    && is_private_ip(embedded(segments[6], segments[7])))
                || (segments[..6].iter().all(|segment| *segment == 0)
                    && is_private_ip(embedded(segments[6], segments[7])))
        }
    }
}

/// The same site, give or take a leading `www.`.
pub fn same_site(first: &str, second: &str) -> bool {
    first.trim_start_matches("www.") == second.trim_start_matches("www.")
}

/// `github.com/owner/repo/blob/...` pages are heavy HTML; the raw file is the same text.
pub fn raw_github(url: &str) -> String {
    let Some(path) = url.strip_prefix("https://github.com/") else {
        return url.to_owned();
    };
    let parts: Vec<&str> = path.splitn(4, '/').collect();
    match parts.as_slice() {
        [owner, repository, "blob", rest] => {
            format!("https://raw.githubusercontent.com/{owner}/{repository}/{rest}")
        }
        _ => url.to_owned(),
    }
}

/// Resolves a link or a `Location` header against the address of the page it came from.
pub fn resolve(base: &str, reference: &str) -> String {
    let reference = reference.trim();
    if has_scheme(reference) {
        return reference.to_owned();
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return reference.to_owned();
    };
    if let Some(network) = reference.strip_prefix("//") {
        return format!("{scheme}://{network}");
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..authority_end]);
    let after = rest[authority_end..].split('#').next().unwrap_or_default();
    let path = after.split('?').next().unwrap_or_default();
    let path = if path.is_empty() { "/" } else { path };
    match reference.chars().next() {
        None => format!("{origin}{after}"),
        Some('/') => format!("{origin}{}", normalize(reference)),
        Some('?') => format!("{origin}{path}{reference}"),
        Some('#') => format!("{origin}{after}{reference}"),
        Some(_) => {
            let directory = &path[..path.rfind('/').map_or(0, |slash| slash + 1)];
            format!("{origin}{}", normalize(&format!("{directory}{reference}")))
        }
    }
}

fn has_scheme(text: &str) -> bool {
    text.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|character: char| character.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
    })
}

/// Removes `.` and `..` segments from an absolute path, keeping the query as it is.
fn normalize(reference: &str) -> String {
    let (path, query) = match reference.find(['?', '#']) {
        Some(index) => reference.split_at(index),
        None => (reference, ""),
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/').skip(1) {
        match segment {
            "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let trailing = path.ends_with("/.") || path.ends_with("/..");
    let mut normalized = format!("/{}", segments.join("/"));
    if trailing && !normalized.ends_with('/') {
        normalized.push('/');
    }
    normalized + query
}

/// Percent-encodes spaces, quotes and non-ASCII characters that models leave in URLs.
fn encode_unsafe(url: &str) -> String {
    let mut encoded = String::with_capacity(url.len());
    for character in url.chars() {
        if character.is_ascii_graphic() && !"\"<>`{}|\\^".contains(character) {
            encoded.push(character);
        } else {
            let mut bytes = [0; 4];
            for byte in character.encode_utf8(&mut bytes).bytes() {
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_other_schemes_and_credentials() {
        assert!(
            parse("file:///etc/passwd")
                .unwrap_err()
                .contains("only http")
        );
        assert!(parse("ftp://example.com/a").is_err());
        assert!(
            parse("https://user:pass@example.com/")
                .unwrap_err()
                .contains("password")
        );
        assert!(parse("example.com").unwrap_err().contains("full URL"));
        let address = parse("https://Example.com/a b#part").unwrap();
        assert_eq!(address.url, "https://Example.com/a%20b");
        assert_eq!(address.host, "example.com");
    }

    #[test]
    fn knows_private_names_and_addresses() {
        for host in [
            "localhost",
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "printer",
            "nas.local",
            "db.internal",
            "app.localhost",
        ] {
            assert!(is_private_name(host), "{host}");
        }
        for host in ["example.com", "93.184.216.34", "2606:4700::1111", "8.8.8.8"] {
            assert!(!is_private_name(host), "{host}");
        }
    }

    #[test]
    fn resolves_links_against_the_page() {
        let base = "https://example.com/docs/guide/intro.html?x=1#top";
        assert_eq!(
            resolve(base, "setup.html"),
            "https://example.com/docs/guide/setup.html"
        );
        assert_eq!(resolve(base, "../api/"), "https://example.com/docs/api/");
        assert_eq!(
            resolve(base, "/blog?page=2"),
            "https://example.com/blog?page=2"
        );
        assert_eq!(
            resolve(base, "//cdn.example.com/a"),
            "https://cdn.example.com/a"
        );
        assert_eq!(
            resolve(base, "?y=2"),
            "https://example.com/docs/guide/intro.html?y=2"
        );
        assert_eq!(
            resolve(base, "#usage"),
            "https://example.com/docs/guide/intro.html?x=1#usage"
        );
        assert_eq!(
            resolve(base, "mailto:me@example.com"),
            "mailto:me@example.com"
        );
        assert_eq!(resolve("https://example.com", "a"), "https://example.com/a");
    }

    #[test]
    fn turns_github_blobs_into_raw_files() {
        assert_eq!(
            raw_github("https://github.com/owner/repo/blob/main/src/lib.rs"),
            "https://raw.githubusercontent.com/owner/repo/main/src/lib.rs"
        );
        assert_eq!(
            raw_github("https://github.com/owner/repo"),
            "https://github.com/owner/repo"
        );
    }
}

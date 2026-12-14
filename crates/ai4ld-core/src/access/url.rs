use std::net::{IpAddr, Ipv4Addr};
use std::sync::LazyLock;

// Public entry points only. Validate the same IDNA / numeric-host normalization
// that navigation uses, without resolving names or contacting the site.
pub(super) fn public(raw: &str) -> bool {
    public_http(raw, true).is_some() && !raw.contains('#') && !sensitive(raw)
}

pub(crate) fn public_http(raw: &str, allow_mapped_ipv4: bool) -> Option<reqwest::Url> {
    let (scheme, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty()
        || authority.contains('@')
        || authority.ends_with(':')
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !scheme.eq_ignore_ascii_case(url.scheme())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() == Some(0)
    {
        return None;
    }
    let host = url.host_str()?;
    let valid = if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        public_ip(if allow_mapped_ipv4 {
            ip.to_canonical()
        } else {
            ip
        })
    } else {
        let host = host.strip_suffix('.').unwrap_or(host);
        host.len() <= 253
            && host.contains('.')
            && !host.ends_with(".localhost")
            && !host.ends_with(".local")
            && host.split('.').all(|part| {
                (1..=63).contains(&part.len())
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
    };
    valid.then_some(url)
}

pub(crate) fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => global_v4(ip),
        IpAddr::V6(ip) => {
            matches!(ip.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002 | 0x3fff, ..]
                )
        }
    }
}

fn global_v4(ip: Ipv4Addr) -> bool {
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !matches!(
            ip.octets(),
            [0 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [192, 0, 0, _]
                | [192, 88, 99, _]
                | [198, 18..=19, ..]
        )
}

pub(crate) fn sensitive(raw: &str) -> bool {
    static SECRET: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        concat!(
            r"(?i-u:(?:[?&;/#]|^)(?:",
            r"[a-z0-9_.-]*(?:password|passwd|secret|credential|token|signature|ticket|session|saml|nonce|cookie|assertion)[a-z0-9_.-]*|",
            r"(?:api|auth|access|private|public|client|authorization|verification|one_time)?[-_.]?(?:key|code)|",
            r"username|user|pwd|auth|authorization|relaystate|state|otp|expires|sid|sig|jwt|bearer",
            r")=|/(?:ticket|token|password|otp|session|code)/)|://[^/?#]*@",
        )
    ).unwrap()
    });
    // Check the original form and nested, encoded redirects. Do not normalize
    // away path segments or publish an input we cannot finish inspecting.
    let mut value = raw.to_owned();
    for _ in 0..4 {
        if SECRET.is_match(&value) {
            return true;
        }
        if !value.contains('%') {
            return false;
        }
        let encoded = format!("v={}", value.replace('&', "%26"));
        let decoded = form_urlencoded::parse(encoded.as_bytes())
            .next()
            .unwrap()
            .1
            .into_owned();
        if decoded == value {
            return false;
        }
        value = decoded;
    }
    true
}

/// For managed pages only. Keep the native URL private to the browser.
/// Same-document changes can introduce authentication data after preparation.
pub fn display_address(raw: &str) -> String {
    if raw == "about:blank" {
        return raw.into();
    }
    let Ok(mut url) = reqwest::Url::parse(raw) else {
        return String::new();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return String::new();
    }
    url.set_query(None);
    url.set_fragment(None);
    if sensitive(url.as_str()) {
        return url.origin().ascii_serialization();
    }
    url.to_string()
}

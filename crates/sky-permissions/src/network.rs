//! Classifying where an outbound request would go.
//!
//! Sky only talks to the providers the user configured. This module answers
//! the question every outbound path must ask first: is this target this
//! machine, the local network, or the internet, and is it one that must never
//! be contacted (cloud metadata services, unspecified or multicast addresses)?
//!
//! Classification is by the literal host in the URL. A host name is not
//! resolved here; callers that need to stop DNS rebinding must check the
//! address they actually connect to with [`classify_ip`].

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::Serialize;
use url::{Host, Url};

/// Where a host is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HostClass {
    /// This machine (`localhost`, 127.0.0.0/8, ::1).
    Loopback,
    /// The local network (RFC 1918, unique-local IPv6, `.local` names, CGNAT).
    Private,
    /// Link-local addresses (169.254.0.0/16, fe80::/10), where cloud
    /// metadata services live.
    LinkLocal,
    /// A public address or a host name that is not obviously local.
    Public,
    /// Never a legitimate target: unspecified, broadcast or multicast.
    Forbidden,
}

/// Why a URL was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NetworkError {
    #[error("the URL could not be parsed")]
    Invalid,
    #[error("only http and https are allowed")]
    Scheme,
    #[error("the URL must not contain a user name or password")]
    Credentials,
    #[error("the URL has no host")]
    NoHost,
    #[error("this address must never be contacted ({0})")]
    Forbidden(&'static str),
}

/// Host names of cloud instance metadata services.
const METADATA_HOSTS: &[&str] = &[
    "metadata.google.internal",
    "metadata.goog",
    "metadata",
    "instance-data",
    "instance-data.ec2.internal",
];

/// Classifies an IP address. IPv4-mapped IPv6 addresses are classified as
/// the IPv4 address they carry.
pub fn classify_ip(ip: IpAddr) -> HostClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => classify_v4(v4),
            None => classify_v6(v6),
        },
    }
}

fn classify_v4(ip: Ipv4Addr) -> HostClass {
    let [a, b, ..] = ip.octets();
    if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() || a == 0 {
        HostClass::Forbidden
    } else if ip.is_loopback() {
        HostClass::Loopback
    } else if ip.is_link_local() {
        HostClass::LinkLocal
    } else if ip.is_private() || (a == 100 && (64..128).contains(&b)) {
        HostClass::Private
    } else {
        HostClass::Public
    }
}

fn classify_v6(ip: Ipv6Addr) -> HostClass {
    let first = ip.segments()[0];
    if ip.is_unspecified() || ip.is_multicast() {
        HostClass::Forbidden
    } else if ip.is_loopback() {
        HostClass::Loopback
    } else if first & 0xffc0 == 0xfe80 {
        HostClass::LinkLocal
    } else if first & 0xfe00 == 0xfc00 {
        HostClass::Private
    } else {
        HostClass::Public
    }
}

/// Classifies the host of a parsed URL.
pub fn classify_url(url: &Url) -> Option<HostClass> {
    Some(match url.host()? {
        Host::Ipv4(ip) => classify_ip(IpAddr::V4(ip)),
        Host::Ipv6(ip) => classify_ip(IpAddr::V6(ip)),
        Host::Domain(name) => classify_name(name),
    })
}

fn classify_name(name: &str) -> HostClass {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name == "localhost" || name.ends_with(".localhost") {
        HostClass::Loopback
    } else if METADATA_HOSTS.contains(&name.as_str()) {
        HostClass::LinkLocal
    } else if name.ends_with(".local")
        || name.ends_with(".lan")
        || name.ends_with(".home.arpa")
        || name.ends_with(".internal")
        || !name.contains('.')
    {
        HostClass::Private
    } else {
        HostClass::Public
    }
}

/// Checks a URL Sky is about to contact. Refuses non-HTTP schemes, embedded
/// credentials, and targets that are never legitimate: unspecified,
/// broadcast and multicast addresses, and link-local addresses including
/// cloud metadata services. Returns the host's class for everything else, so
/// the caller can apply its own rules (for example "plain http only to
/// loopback").
pub fn check_outbound(raw: &str) -> Result<HostClass, NetworkError> {
    let url = Url::parse(raw.trim()).map_err(|_| NetworkError::Invalid)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(NetworkError::Scheme);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(NetworkError::Credentials);
    }
    match classify_url(&url).ok_or(NetworkError::NoHost)? {
        HostClass::Forbidden => Err(NetworkError::Forbidden(
            "unspecified, broadcast or multicast address",
        )),
        HostClass::LinkLocal => Err(NetworkError::Forbidden(
            "link-local address, used by cloud metadata services",
        )),
        class => Ok(class),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(url: &str) -> HostClass {
        classify_url(&Url::parse(url).unwrap()).unwrap()
    }

    #[test]
    fn loopback_forms() {
        for url in [
            "http://localhost:11434",
            "http://LOCALHOST.",
            "http://app.localhost",
            "http://127.0.0.1",
            "http://127.1.2.3",
            "http://[::1]",
            "http://[::ffff:127.0.0.1]",
            // The URL parser normalises these to 127.0.0.1.
            "http://2130706433",
            "http://0x7f.1",
            "http://0177.0.0.1",
        ] {
            assert_eq!(class(url), HostClass::Loopback, "{url}");
        }
    }

    #[test]
    fn private_and_public() {
        for url in [
            "http://10.0.0.1",
            "http://172.16.5.4",
            "http://192.168.1.10",
            "http://100.64.0.1",
            "http://[fd00::1]",
            "http://nas.local",
            "http://printer",
            "http://box.home.arpa",
        ] {
            assert_eq!(class(url), HostClass::Private, "{url}");
        }
        for url in [
            "https://api.example.com",
            "http://8.8.8.8",
            "http://[2001:4860::1]",
        ] {
            assert_eq!(class(url), HostClass::Public, "{url}");
        }
    }

    #[test]
    fn metadata_and_link_local_are_refused() {
        for url in [
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254",
            "http://[fe80::1]",
            "http://[::ffff:169.254.169.254]",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://0xa9fea9fe",
        ] {
            assert!(
                matches!(check_outbound(url), Err(NetworkError::Forbidden(_))),
                "{url}"
            );
        }
    }

    #[test]
    fn unusable_targets_are_refused() {
        for url in [
            "http://0.0.0.0:11434",
            "http://[::]",
            "http://255.255.255.255",
            "http://224.0.0.1",
            "http://[ff02::1]",
        ] {
            assert!(
                matches!(check_outbound(url), Err(NetworkError::Forbidden(_))),
                "{url}"
            );
        }
        assert_eq!(
            check_outbound("file:///etc/passwd"),
            Err(NetworkError::Scheme)
        );
        assert_eq!(check_outbound("ftp://x.example"), Err(NetworkError::Scheme));
        assert_eq!(
            check_outbound("https://user:pw@api.example.com"),
            Err(NetworkError::Credentials)
        );
        assert_eq!(check_outbound("not a url"), Err(NetworkError::Invalid));
    }

    #[test]
    fn allowed_targets_report_their_class() {
        assert_eq!(
            check_outbound("http://127.0.0.1:11434"),
            Ok(HostClass::Loopback)
        );
        assert_eq!(
            check_outbound("https://api.example.com/v1"),
            Ok(HostClass::Public)
        );
        assert_eq!(
            check_outbound("http://192.168.0.5:1234"),
            Ok(HostClass::Private)
        );
    }
}

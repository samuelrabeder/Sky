//! Release channels and the URLs of their update feeds.

use std::fmt;
use std::str::FromStr;

use semver::Version;
use serde::{Deserialize, Serialize};
use url::Url;

/// A release channel. Users pick one; builds belong to exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Tagged releases without a pre-release suffix.
    #[default]
    Stable,
    /// `X.Y.Z-beta.N` pre-releases.
    Beta,
    /// Automatic builds of the development branch, `X.Y.Z-alpha.nightly.YYYYMMDD`.
    Nightly,
}

impl Channel {
    pub const ALL: [Channel; 3] = [Channel::Stable, Channel::Beta, Channel::Nightly];

    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
            Channel::Nightly => "nightly",
        }
    }

    /// The channel a build with this version belongs to. Anything with an
    /// unknown pre-release label is treated as nightly: the least stable
    /// reading is the safe one for a user who must be told what they run.
    pub fn of_version(version: &Version) -> Channel {
        let pre = version.pre.as_str();
        if pre.is_empty() {
            Channel::Stable
        } else if pre.starts_with("beta.") {
            Channel::Beta
        } else {
            Channel::Nightly
        }
    }

    /// URL of the manifest that lists the newest build of this channel.
    ///
    /// `base` is the releases page of the project, for example
    /// `https://example.org/owner/repo/releases`. Stable uses the host's
    /// "latest release" redirect, which never points at a pre-release; beta
    /// and nightly use rolling tags (`channel-beta`, `channel-nightly`).
    pub fn feed_url(self, base: &str) -> Result<Url, ChannelError> {
        let base = checked_base(base)?;
        let path = match self {
            Channel::Stable => format!("{base}/latest/download/latest.json"),
            Channel::Beta => format!("{base}/download/channel-beta/latest.json"),
            Channel::Nightly => format!("{base}/download/channel-nightly/latest.json"),
        };
        Url::parse(&path).map_err(|e| ChannelError::BadBase(e.to_string()))
    }
}

/// URL of the manifest published with one specific release, used to go back
/// to a known earlier version.
pub fn version_feed_url(base: &str, version: &Version) -> Result<Url, ChannelError> {
    let base = checked_base(base)?;
    Url::parse(&format!("{base}/download/v{version}/latest.json"))
        .map_err(|e| ChannelError::BadBase(e.to_string()))
}

fn checked_base(base: &str) -> Result<&str, ChannelError> {
    let trimmed = base.trim_end_matches('/');
    let url = Url::parse(trimmed).map_err(|e| ChannelError::BadBase(e.to_string()))?;
    if url.scheme() != "https" {
        return Err(ChannelError::NotHttps);
    }
    if url.query().is_some() || url.fragment().is_some() || url.host_str().is_none() {
        return Err(ChannelError::BadBase(
            "must be a plain https URL without query or fragment".into(),
        ));
    }
    Ok(trimmed)
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ChannelError {
    #[error("update feeds must use https")]
    NotHttps,
    #[error("invalid update base URL: {0}")]
    BadBase(String),
    #[error("unknown channel {0:?} (expected stable, beta or nightly)")]
    Unknown(String),
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Channel {
    type Err = ChannelError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "stable" => Ok(Channel::Stable),
            "beta" => Ok(Channel::Beta),
            "nightly" => Ok(Channel::Nightly),
            other => Err(ChannelError::Unknown(other.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://example.org/owner/repo/releases";

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn channels_are_inferred_from_the_version() {
        assert_eq!(Channel::of_version(&v("1.2.3")), Channel::Stable);
        assert_eq!(Channel::of_version(&v("1.2.3-beta.4")), Channel::Beta);
        assert_eq!(
            Channel::of_version(&v("1.2.3-alpha.nightly.20261219")),
            Channel::Nightly
        );
        assert_eq!(Channel::of_version(&v("1.2.3-rc.1")), Channel::Nightly);
    }

    #[test]
    fn semver_orders_the_channels_nightly_beta_stable() {
        let nightly = v("0.2.0-alpha.nightly.20261219");
        let later_nightly = v("0.2.0-alpha.nightly.20261220");
        let beta = v("0.2.0-beta.1");
        let stable = v("0.2.0");
        assert!(nightly < later_nightly);
        assert!(later_nightly < beta);
        assert!(beta < v("0.2.0-beta.10"));
        assert!(v("0.2.0-beta.10") < stable);
        assert!(stable < v("0.2.1-alpha.nightly.20270101"));
    }

    #[test]
    fn feed_urls_per_channel() {
        assert_eq!(
            Channel::Stable.feed_url(BASE).unwrap().as_str(),
            "https://example.org/owner/repo/releases/latest/download/latest.json"
        );
        assert_eq!(
            Channel::Beta
                .feed_url(&format!("{BASE}/"))
                .unwrap()
                .as_str(),
            "https://example.org/owner/repo/releases/download/channel-beta/latest.json"
        );
        assert_eq!(
            Channel::Nightly.feed_url(BASE).unwrap().as_str(),
            "https://example.org/owner/repo/releases/download/channel-nightly/latest.json"
        );
        assert_eq!(
            version_feed_url(BASE, &v("0.1.0")).unwrap().as_str(),
            "https://example.org/owner/repo/releases/download/v0.1.0/latest.json"
        );
    }

    #[test]
    fn plain_http_and_odd_bases_are_rejected() {
        for bad in [
            "http://example.org/releases",
            "ftp://example.org/releases",
            "https://example.org/releases?x=1",
            "https://example.org/releases#frag",
            "not a url",
            "",
        ] {
            assert!(Channel::Stable.feed_url(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            Channel::Stable.feed_url("http://example.org/r"),
            Err(ChannelError::NotHttps)
        );
    }

    #[test]
    fn parsing_and_serialising_round_trip() {
        for c in Channel::ALL {
            assert_eq!(c.as_str().parse::<Channel>().unwrap(), c);
            let json = serde_json::to_string(&c).unwrap();
            assert_eq!(json, format!("\"{}\"", c.as_str()));
            assert_eq!(serde_json::from_str::<Channel>(&json).unwrap(), c);
        }
        assert!("Stable".parse::<Channel>().is_err());
        assert!("".parse::<Channel>().is_err());
    }
}

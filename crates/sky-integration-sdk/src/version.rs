//! Versioning of the plugin API and the manifest format.

use semver::{Version, VersionReq};

/// Semantic version of the plugin API implemented by this SDK and host.
///
/// - Major: breaking change to the [`crate::Integration`] trait, the context
///   or the manifest. Extensions built for another major version are refused.
/// - Minor: additive change (new optional manifest field, new context helper
///   with a default). Older extensions keep working.
/// - Patch: documentation or behaviour fixes without API changes.
pub const SDK_API_VERSION: &str = "1.0.0";

/// Version of the manifest JSON format. Bumped together with an SDK major
/// version when the format changes incompatibly.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// The parsed [`SDK_API_VERSION`].
pub fn sdk_api_version() -> Version {
    Version::parse(SDK_API_VERSION).expect("SDK_API_VERSION is valid semver")
}

/// Checks a manifest's `sdk` requirement (for example `"^1.0"`) against the
/// API version of this host.
pub fn check_sdk_requirement(requirement: &str) -> Result<(), String> {
    let req = VersionReq::parse(requirement)
        .map_err(|e| format!("`sdk` is not a valid version requirement: {e}"))?;
    if req.comparators.is_empty() {
        return Err(
            "`sdk` must name a version range such as \"^1.0\"; \"*\" is not accepted".into(),
        );
    }
    let current = sdk_api_version();
    if req.matches(&current) {
        Ok(())
    } else {
        Err(format!(
            "extension requires plugin API {requirement}, this Sky provides {current}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatible_requirements() {
        assert!(check_sdk_requirement("^1.0").is_ok());
        assert!(check_sdk_requirement("1").is_ok());
        assert!(check_sdk_requirement(">=1.0, <2").is_ok());
    }

    #[test]
    fn incompatible_requirements() {
        assert!(check_sdk_requirement("^2.0").is_err());
        assert!(check_sdk_requirement("^1.5").is_err());
        assert!(check_sdk_requirement("*").is_err());
        assert!(check_sdk_requirement("not a version").is_err());
    }
}

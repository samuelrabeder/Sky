# Package-manager templates

Templates for WinGet, Homebrew and Flatpak. They are **not** submitted anywhere. At release time
`scripts/release/render-packaging.py` fills them from the real `SHA256SUMS` of a build
(`{{VERSION}}`, `{{DOWNLOAD_URL}}`, `{{SHA256:<FILE KEY>}}`, see its docstring) and refuses to produce
output when a hash is missing. The rendered files end up in the release bundle under `packaging/`.
`scripts/release/validate-packaging.py` then checks them (official WinGet schemas, AppStream,
desktop entry, Flatpak manifest, cask syntax). Keep scalars that YAML could type as a date or a
number (`PackageVersion`, `ReleaseDate`, hashes) quoted.

What each one still needs before it can be submitted is listed in
[docs/DISTRIBUTION.md](../docs/DISTRIBUTION.md#what-is-still-needed-before-a-public-release).

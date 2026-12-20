# Distribution, updates and installation

Status: **work in progress** (branch `infrastructure/distribution`). What exists is listed with how it was verified in [progress/distribution.md](progress/distribution.md). Nothing here publishes anything; every release step is internal until the owner approves it.

## Formats and targets

| Platform | Formats (Tauri bundle) | Built by CI today |
|---|---|---|
| Linux x64, arm64 | `.deb`, `.rpm`, `.AppImage`, portable `.tar.gz` | No release workflow yet; `ci.yml` builds Linux x64 without bundling. Linux x64 bundles were built and tested locally. |
| Windows x64, arm64 | NSIS `-setup.exe`, `.msi`, portable `.zip` | No |
| macOS Apple Silicon, Intel | `.dmg`, `.app`, portable `.zip` | No |

`tauri.conf.json` has `"targets": "all"`; Tauri builds the formats that exist for the host OS. Windows installs per user without administrator rights (NSIS `currentUser`); the MSI installs per machine.

## Versioning

* One source of truth: `[workspace.package] version` in `Cargo.toml`. `tauri.conf.json` has no `version`. `scripts/release/version.py check` fails if `package.json`, the lock files or `Cargo.lock` disagree.
* The committed version is the *next release* (`0.2.0`). Channels derive build versions: stable `0.2.0`, beta `0.2.0-beta.N`, nightly `0.2.0-alpha.nightly.YYYYMMDD`. SemVer orders them nightly < beta < stable.
* **Debian caveat (found and fixed):** Tauri writes the SemVer string into the `.deb` unchanged, and dpkg then sorts `0.2.0-beta.1` *above* `0.2.0`. `scripts/release/normalize-deb.py` rewrites it to `0.2.0~beta.1` and rebuilds the archive with `SOURCE_DATE_EPOCH` timestamps. RPM is already correct (`0.1.0~beta.1`).
* **MSI caveat:** Windows Installer ignores the fourth version field when deciding whether something is an upgrade, so beta and nightly `.msi` files cannot upgrade each other in place. They are for testing; the NSIS installer and the updater serve those channels.

## Update mechanism

Implemented in `crates/sky-update` (no network, fully unit-tested) and `apps/desktop/src-tauri/src/updates.rs` (glue to `tauri-plugin-updater`, which downloads, verifies and installs).

* **Opt-in.** No network request happens unless the user presses *Check now* or turns on the daily check (off by default). The request is one HTTPS GET of a small JSON file; Sky sends no identifier.
* **Channels.** Stable uses the host's "latest release" URL (never a pre-release); beta and nightly use rolling tags `channel-beta` and `channel-nightly`. The channel is a user setting stored in `update-state.json`.
* **Signed.** Update files are signed with a Tauri/minisign key. The app embeds only the public key (compile-time `SKY_UPDATER_PUBKEY`). `requireSignedVersion` is on, so a feed cannot pair a newer version number with an older signed artifact.
* **Who may update.** Only installs that Sky owns update themselves: Windows installer, macOS app, AppImage. `.deb`/`.rpm` (system package manager), Flatpak, portable copies and development builds only show where updates come from.
* **No feed, no updater.** A build without `SKY_UPDATE_BASE_URL` and `SKY_UPDATER_PUBKEY` contains no updater plugin and says so in Settings > Updates.
* **Before installing:** a consistent snapshot of `sky.db` (`VACUUM INTO`) and `providers.json` is taken, the update is recorded, and only then is the installer started. If the backup or the record fails, nothing is installed.
* **Rollback.** *Go back to X* installs the earlier version from its own signed release manifest (`releases/download/vX/latest.json`) and asks its first start to restore the snapshot before the database is opened. The newer data is kept as `*.before-restore-*` files, never deleted. Only the build with exactly that version acts on the restore request.
* **Crash loop.** A new version that is started more than three times without running for 20 seconds is reported in Settings with a way back. Nothing is rolled back automatically.
* **When the window does not open:** `sky-desktop --list-snapshots` and `sky-desktop --restore-data [id] --yes` restore the last snapshot from a terminal.

## Data migration and damaged data

* `sky-store` migrates the database in ordered, transactional steps. New: before migrating existing data it writes `sky.db.pre-v<N>.bak` and refuses to migrate if that backup fails.
* A database from a newer Sky is opened read-only and never modified (so downgrades never corrupt data). A damaged database or update state is moved aside (`.invalid-<time>`), never deleted.

## Portable mode

A file named `sky-portable` next to the program (next to the `.app` on macOS, next to the AppImage on Linux) keeps data, configuration and the update state in `sky-data/` beside it. API keys stay in the OS credential store on purpose; they are not written to files. Portable copies do not update themselves. (`scripts/release/portable.py` builds the archives; it has not been run in CI yet.)

## Uninstalling cleanly

Installers cannot reach the credential store or the login item, so the program does it: `sky-desktop --purge-user-data --yes` removes stored provider keys, the login item, and the data, config, cache and snapshot folders (only folders named `dev.sky.desktop` or `sky-data`). The NSIS uninstaller also removes the Windows login-item value. Homebrew's `zap` lists the macOS folders.

## Supply chain

* `scripts/release/checksums.py` creates and strictly verifies `SHA256SUMS` (`sha256sum -c` compatible).
* `crates/sky-update/src/bin/sky-verify.rs` verifies a release file against the update public key independently of the updater plugin (the release job should run it on every `.sig`).
* Build reproducibility: `--locked`, `npm ci`, pinned toolchain, `SOURCE_DATE_EPOCH`, path remapping are *planned* for the release workflow and have not been demonstrated yet.
* SBOM (CycloneDX) is planned; not generated yet.

## What is still needed before a public release

These need the owner; none can be done from a build job.

1. **Updater signing key:** `npx tauri signer generate -w sky-updater.key`; store the private key and password as repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, the public key as repository variable `SKY_UPDATER_PUBKEY`. Back the key up: losing it strands every installed copy.
2. **Windows code signing** (paid, not purchased): an Authenticode certificate (OV/EV or a managed signing service). Without it SmartScreen warns on every download.
3. **macOS signing and notarisation** (paid, not purchased): Apple Developer Program; `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`. Without them Gatekeeper blocks the app.
4. **Linux:** a GPG key to sign `SHA256SUMS` (free).
5. **Repository visibility:** the update feeds and WinGet/Homebrew/Flatpak sources need publicly downloadable release assets; the repository is private.
6. **Package managers:** WinGet needs a pull request to the community repository; Homebrew a tap repository; Flatpak a Flathub submission (which prefers building from source). Templates are in `packaging/`; `ProductCode` for WinGet must be read from a real Windows install first.
7. **Windows ARM64, macOS Intel, Linux ARM64:** build and test on real runners/hardware (see the progress file).

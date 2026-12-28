# Distribution, updates and installation

Status: **work in progress** (branch `infrastructure/distribution`). What exists is listed with how it was verified in [progress/distribution.md](progress/distribution.md). Nothing here publishes anything; every release step is internal until the owner approves it.

## Formats and targets

| Platform | Formats (Tauri bundle) | Built by CI today |
|---|---|---|
| Linux x64, arm64 | `.deb`, `.rpm`, `.AppImage`, portable `.tar.gz` | x64 and arm64 (native `ubuntu-22.04-arm` runner): all four as unsigned artifacts (`bundles.yml`). x64 built, staged and started locally under Xvfb on 2026-12-21; arm64 built in public CI on 2026-12-27, not started on ARM hardware |
| Windows x64, arm64 | NSIS `-setup.exe`, `.msi`, portable `.zip` | x64: NSIS, MSI, portable; arm64 (cross-built on x64): NSIS and portable, no MSI because WiX 3 has no ARM64 support. Unsigned artifacts. x64 is installed and started by the lifecycle job; arm64 is built only, never started |
| macOS Apple Silicon, Intel | `.dmg`, `.app`, portable `.zip` | arm64 and x64: `.dmg` and portable as unsigned artifacts (`bundles.yml`); both built in public CI on 2026-12-27 |

**Unsigned bundles in CI** (`.github/workflows/bundles.yml`, from 2026-12-21): after CI has passed for a push to `main` (the public repository, where Actions minutes are free) and on manual start. The install lifecycle test follows after the bundles. They run one after another because runners for Apple chips are scarce and a job that waits too long for one is cancelled. Each platform builds with `tauri build --ci --target … --bundles … -- --locked`, stages the files under canonical names with `scripts/release/stage.py` (Debian packages normalised with `SOURCE_DATE_EPOCH` = commit time), builds the portable archive (`portable.py`) and a CycloneDX SBOM (`sbom.py`), writes and verifies `SHA256SUMS-<platform>`, and uploads everything as a workflow artifact kept 14 days. A final **preview** job downloads all platforms, checks each platform's checksums, writes one combined `SHA256SUMS`, renders the WinGet, Homebrew and Flatpak files from those hashes with `render-packaging.py` (download URLs point at the repository's releases page; nothing is submitted), validates them with `validate-packaging.py` (WinGet against Microsoft's official 1.9.0 schemas pinned by commit and hash, `appstreamcli validate --pedantic`, `desktop-file-validate`, `flatpak-builder --show-manifest` with any warning as an error, `ruby -c` on the cask, plus version, URL and hash checks across files), and checks that `updater-manifest.py` refuses to write `latest.json` for unsigned files. Its artifact holds `SHA256SUMS`, the SBOMs and `packaging/`. No signing key, updater key or Apple/Windows signing secret is available to the job, so the files are unsigned, carry no updater, and Windows SmartScreen and macOS Gatekeeper will warn. They are test builds, not releases: no tag, no GitHub release, no updater manifest. Those still need the owner's go.

**Install lifecycle in CI** (`.github/workflows/lifecycle.yml`, from 2026-12-21, public repository only): every platform builds its installers twice, as the committed version N and as N+1 (`version.py bump patch`, not committed), then runs:
* Linux x64 (`scripts/test/lifecycle-linux.sh`): deb first install, reinstall, upgrade, downgrade, damaged and newer data, `--purge-user-data`, uninstall/purge, unmet dependency, offline install, AppImage as an unprivileged user, and rpm install/upgrade/downgrade/erase in a scratch root. Run locally on 2026-12-21 with real 0.1.0 and 0.1.1 bundles: 44 pass, 0 fail, 1 skip (rpm dependency resolution needs Fedora/openSUSE). The first public run the same day had 43 pass and 1 fail: the runner presets `XDG_CONFIG_HOME`, so the app did not use the test's throw-away home. The script now clears the XDG variables.
* Windows x64 (`scripts/test/lifecycle-windows.ps1`): silent per-user NSIS install, checked through its uninstall entry (HKCU); start; upgrade in place with data kept; `--purge-user-data`; silent uninstall, including removal of the login item by the installer hook. Then per-machine MSI install (HKLM, Program Files), major upgrade and silent uninstall. Public run on 2026-12-22: 22 pass, 1 fail. The MSI did not install below Program Files, because the per-user uninstaller left its install folder in the registry (`HKCU\Software\<publisher>\Sky`) and Tauri's MSI template looks there first. The uninstaller hook now removes that value; the later run on 2026-12-22 (export `ae151523`) confirmed it: 23 pass, 0 fail. An MSI installed while the per-user version is still present follows that folder too: uninstall the per-user version first.
* macOS arm64 and x64 (`scripts/test/lifecycle-macos.sh`): DMG layout and checksum, copy to `/Applications`, start, upgrade and downgrade by replacing the app with data kept, `--purge-user-data`, removal. Gatekeeper on a quarantined copy is reported, and is expected to refuse until the app is signed and notarised. First public run on 2026-12-21 failed because `hdiutil attach` waits for agreement to the licence shown by the image (`bundle.licenseFile`); the script now answers it, and the public run on 2026-12-22 passed on both architectures. The later run that day passed on x64 (20 pass, 2 skipped because the build is unsigned); the arm64 job was cancelled because no runner was available. Both architectures passed again on 2026-12-27 (export `de16ff2`). The x64 job uses the `macos-15-intel` runner.

**Third-party notices** (`scripts/release/notices.py`, from 2026-12-22): the licence, copyright and notice texts of every crate linked into the app and every npm package in the web view, per target (Linux x64: 575 packages, 955 KB). A package without a licence file and without a declared licence stops the build. The bundle workflow puts the file into every installer and the portable archive and next to the downloads, so it is in `SHA256SUMS` too. A local `tauri build` leaves it out unless `--config src-tauri/tauri.notices.conf.json` is given. Checked with real deb and rpm packages; the other formats run only in the public CI. **Open:** the AppImage also contains system libraries of the build machine (WebKitGTK and others, partly LGPL). Their licence texts are not collected yet.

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

### Testing the update flow locally (Linux)

`scripts/test/update-feed.py` builds and serves a release feed on `https://localhost:8443` with a throw-away CA. The run on 2026-12-21 (Linux x64, Xvfb, real signed AppImages) went like this:

1. Generate a test updater key: `npx tauri signer generate --ci -p "" -w KEY`. Generate a test CA and a `localhost` server certificate with `openssl`.
2. Build version N and N+1 (`version.py set`). Set `SKY_UPDATE_BASE_URL=https://localhost:8443/o/r/releases`, `SKY_UPDATER_PUBKEY`, `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, then run `tauri build --bundles appimage --config '{"bundle":{"createUpdaterArtifacts":true},"plugins":{"updater":{"pubkey":"<pubkey>","endpoints":[]}}}'`. **The release workflow needs both config keys.** Without `plugins.updater` the bundler stops with "plugins > updater doesn't exist", and without `createUpdaterArtifacts` no `.sig` is written.
3. Rename the files to `Sky-<v>-linux-x64.AppImage(.sig)`, then run `update-feed.py prepare --base-url … --out FEED --release N --release N1`. This runs `updater-manifest.py` with the real signatures. Then run `update-feed.py serve --root FEED --cert … --key … --log requests.log`.
4. Start N from a writable copy with `SSL_CERT_FILE=<system bundle + test CA>` and `APPIMAGE_EXTRACT_AND_RUN=1`. Start the session bus with `dbus-launch`, because `dbus-run-session` ends the bus when the first process exits, so a restarted Sky would lose the keyring.

Results:

- **Update:** Settings > Updates > *Check now* found 0.1.1, and *Install and restart* downloaded it, replaced the AppImage and restarted as 0.1.1. The file hash equals the 0.1.1 build. A snapshot was taken and the data was kept (theme setting, first-run flag). `lastGoodVersion` moved to 0.1.1 after 20 s, and the history shows `updated`.
- **Rollback:** *Go back to 0.1.0* fetched `download/v0.1.0/latest.json` and installed 0.1.0. On restart it restored the snapshot (theme back to the value before the update). The newer database was kept as `sky.db.before-restore-*`, and the history shows `rolledBack`.
- **Wrong signature** (feed entry carrying the 0.1.0 signature): "The update was not installed: The signature verification failed". The AppImage was unchanged and no pending record was left. A snapshot from the attempt remains and is pruned with the others.
- **Untrusted certificate** (test CA not trusted): the check fails with "error sending request", and nothing is downloaded.
- **Found and fixed:** snapshot files were `0644` (R-30). The page said "installed as appImage" (raw id). It claimed "up to date" after a restart without a check, and also next to a failed check. It now says that only after a successful check in the open page.
- **Stuck server** (2026-12-22, server sends 5 MB and then nothing): after 60 s "The update was not installed: the server sent nothing for 60 seconds". The AppImage was unchanged, no pending record was left, and the buttons worked again. With a normal server the same build then updated to 0.1.1 (file hash equal, history `updated`).
- **Not covered:** Windows (NSIS/MSI) and macOS (`.app.tar.gz`) installs through the updater, the beta and nightly feeds, and the crash-loop path with a real broken build.

## Data migration and damaged data

* `sky-store` migrates the database in ordered, transactional steps. New: before migrating existing data it writes `sky.db.pre-v<N>.bak` and refuses to migrate if that backup fails.
* A database from a newer Sky is opened read-only and never modified (so downgrades never corrupt data). A damaged database or update state is moved aside (`.invalid-<time>`), never deleted.

## Portable mode

A file named `sky-portable` next to the program (next to the `.app` on macOS, next to the AppImage on Linux) keeps data, configuration, the update state, Sky's log, caches and (Windows, Linux) the WebView profile in `sky-data/` beside it, through Tauri's `appDirectoriesOverride`. Checked on 2026-12-21 with the portable Linux archive under Xvfb: after a start, the only new files in the home folder were the keyring, the Mesa shader cache and dconf. Before that fix, `sky.log` and the WebView's local storage went to `~/.local/share/dev.sky.desktop`. macOS keeps the WKWebView store in the user's Library; it cannot be moved. API keys stay in the OS credential store on purpose; they are not written to files. Portable copies do not update themselves. (`scripts/release/portable.py` builds the archives; `bundles.yml` runs it for every platform.)

## Uninstalling cleanly

Installers cannot reach the credential store or the login item, so the program does it: `sky-desktop --purge-user-data --yes` removes stored provider keys, the login item, and the data, config, cache and snapshot folders (only folders named `dev.sky.desktop` or `sky-data`). The NSIS uninstaller also removes the Windows login-item value. Homebrew's `zap` lists the macOS folders.

## Supply chain

* `scripts/release/checksums.py` creates and strictly verifies `SHA256SUMS` (`sha256sum -c` compatible).
* `crates/sky-update/src/bin/sky-verify.rs` verifies a release file against the update public key independently of the updater plugin (the release job should run it on every `.sig`).
* Build reproducibility: `--locked`, `npm ci`, pinned toolchain, `SOURCE_DATE_EPOCH`, path remapping are *planned* for the release workflow and have not been demonstrated yet.
* **SBOM:** `scripts/release/sbom.py` writes a CycloneDX 1.5 JSON file per platform: the Rust crates `cargo metadata --locked --filter-platform <target>` resolves from `sky-desktop` (dev-only crates left out, crates.io SHA-256 from `Cargo.lock`) and the non-development npm packages from `package-lock.json` (SHA-512 integrity). Licences are copied as declared. Same inputs give the same file. Checked against the official CycloneDX 1.5 strict schema on 2026-12-21.
* **Tests:** `python3 -m unittest discover -s scripts/release/tests` (53 tests, run in the CI lint job) covers `version.py`, `checksums.py`, `stage.py`, `portable.py`, `normalize-deb.py`, `render-packaging.py`, `updater-manifest.py` and `sbom.py`.

## What is still needed before a public release

These need the owner; none can be done from a build job.

1. **Updater signing key:** `npx tauri signer generate -w sky-updater.key`; store the private key and password as repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, the public key as repository variable `SKY_UPDATER_PUBKEY`. Back the key up: losing it strands every installed copy.
2. **Windows code signing** (paid, not purchased): an Authenticode certificate (OV/EV or a managed signing service). Without it SmartScreen warns on every download.
3. **macOS signing and notarisation** (paid, not purchased): Apple Developer Program; `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`. Without them Gatekeeper blocks the app.
4. **Linux:** a GPG key to sign `SHA256SUMS` (free).
5. **Repository visibility:** the update feeds and WinGet/Homebrew/Flatpak sources need publicly downloadable release assets; the repository is private.
6. **Package managers:** WinGet needs a pull request to the community repository; Homebrew a tap repository; Flatpak a Flathub submission (which prefers building from source). Templates are in `packaging/`; `ProductCode` for WinGet must be read from a real Windows install first.
7. **Windows ARM64, macOS Intel, Linux ARM64:** build and test on real runners/hardware (see the progress file).

#!/usr/bin/env bash
# Install / upgrade / downgrade / uninstall checks for Sky's macOS disk images.
#
#   lifecycle-macos.sh --old-dmg OLD.dmg --new-dmg NEW.dmg [--report report.md]
#
# Needs macOS with a logged-in GUI session (GitHub's macOS runners have one) and write access
# to /Applications. The images are unsigned test builds, copied the way a user drags them,
# without the download quarantine flag; Gatekeeper's verdict on a downloaded copy is reported
# separately and is expected to be a refusal until the app is signed and notarised. Every
# check prints PASS, FAIL or SKIP; a check that cannot run is never reported as a pass.
set -uo pipefail

OLD_DMG="" NEW_DMG="" REPORT=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --old-dmg) OLD_DMG=$2; shift 2 ;;
    --new-dmg) NEW_DMG=$2; shift 2 ;;
    --report) REPORT=$2; shift 2 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
done
[[ -f "$OLD_DMG" && -f "$NEW_DMG" ]] || { echo "--old-dmg and --new-dmg are required" >&2; exit 2; }

APP=/Applications/Sky.app
BIN="$APP/Contents/MacOS/sky-desktop"
DATA="$HOME/Library/Application Support/dev.sky.desktop"
WORK=$(mktemp -d)
MOUNT="$WORK/mnt"
declare -a RESULTS=()
FAILED=0
cleanup() {
  hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  rm -rf "$WORK"
}
trap cleanup EXIT

record() { # status name detail
  RESULTS+=("$1|$2|$3")
  printf '%-5s %s%s\n' "$1" "$2" "${3:+  ($3)}"
  [[ $1 == FAIL ]] && FAILED=$((FAILED + 1))
  return 0
}
check() { # name command...
  local name=$1; shift
  local out
  if out=$("$@" 2>&1); then record PASS "$name" ""; else record FAIL "$name" "$(echo "$out" | tail -n 3 | tr '\n' ' ')"; fi
}

# PlistBuddy prints "File Doesn't Exist" to stdout, so a missing file is checked first.
bundle_version() {
  [[ -f "$APP/Contents/Info.plist" ]] || { echo none; return; }
  /usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$APP/Contents/Info.plist" 2>/dev/null || echo none
}

# The image shows the licence (bundle.licenseFile) and asks for agreement, on the terminal as in
# the Finder. Answer it on stdin and keep hdiutil's output: with -quiet the reason for a failure
# is lost. Not a pipe, because pipefail would report the SIGPIPE of `yes`.
mount_image() { # dmg
  PAGER="cat" hdiutil attach "$1" -nobrowse -readonly -mountpoint "$MOUNT" < <(yes 2>/dev/null)
}

# Copies Sky.app out of a disk image into /Applications, as a drag and drop would.
install_from() { # dmg
  mount_image "$1" || return 1
  [[ -d "$MOUNT/Sky.app" ]] || { hdiutil detach "$MOUNT" -quiet; echo "no Sky.app in $1"; return 1; }
  rm -rf "$APP"
  ditto "$MOUNT/Sky.app" "$APP"
  local rc=$?
  hdiutil detach "$MOUNT" -quiet
  return $rc
}

# Starts the app for N seconds; still running afterwards is a pass.
runs_for() { # seconds
  "$BIN" >"$WORK/app.log" 2>&1 &
  local pid=$!
  sleep "$1"
  if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null; sleep 1; kill -9 "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null
    return 0
  fi
  tail -n 5 "$WORK/app.log"
  return 1
}

rm -rf "$APP" "$DATA"
mkdir -p "$MOUNT"

echo "== disk image layout =="
if mount_image "$NEW_DMG" >"$WORK/attach.log" 2>&1; then
  record PASS "new disk image mounts" ""
  check "image contains Sky.app" test -d "$MOUNT/Sky.app"
  check "image links to /Applications for drag and drop" bash -c "[[ \$(readlink '$MOUNT/Applications') == /Applications ]]"
  hdiutil detach "$MOUNT" -quiet
else
  record FAIL "new disk image mounts" "$(tail -n 3 "$WORK/attach.log" | tr '\n' ' ')"
fi
check "disk image checksum is valid" hdiutil verify -quiet "$NEW_DMG"

echo "== first installation ($OLD_DMG) =="
check "copy Sky.app to /Applications" install_from "$OLD_DMG"
OLD_VERSION=$(bundle_version)
check "bundle has a version ($OLD_VERSION)" test "$OLD_VERSION" != none
check "bundle identifier is dev.sky.desktop" bash -c "[[ \$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' '$APP/Contents/Info.plist') == dev.sky.desktop ]]"
# Informational until a Developer ID exists: an unsigned bundle has at most an ad-hoc signature.
if codesign --verify --deep --strict "$APP" >/dev/null 2>&1; then
  record PASS "bundle signature is consistent (ad-hoc)" ""
else
  record SKIP "bundle signature is consistent" "unsigned test build: $(codesign --verify --deep --strict "$APP" 2>&1 | tail -n 1)"
fi
if runs_for 10; then record PASS "app starts and stays up for 10 s" ""; else record FAIL "app starts and stays up for 10 s" "$(tail -n 3 "$WORK/app.log" | tr '\n' ' ')"; fi
check "first start creates the database" test -f "$DATA/sky.db"
echo "keep-me" > "$DATA/user-file.txt" 2>/dev/null

echo "== upgrade and downgrade =="
check "replace with the new version" install_from "$NEW_DMG"
NEW_VERSION=$(bundle_version)
check "new bundle version ($OLD_VERSION -> $NEW_VERSION)" bash -c "[[ '$NEW_VERSION' != none && '$NEW_VERSION' != '$OLD_VERSION' ]]"
check "upgrade keeps user data" bash -c "[[ \$(cat '$DATA/user-file.txt' 2>/dev/null) == keep-me ]]"
if runs_for 8; then record PASS "app starts after the upgrade" ""; else record FAIL "app starts after the upgrade" "$(tail -n 3 "$WORK/app.log" | tr '\n' ' ')"; fi
check "replace with the old version (downgrade)" install_from "$OLD_DMG"
check "downgrade keeps user data" bash -c "[[ \$(cat '$DATA/user-file.txt' 2>/dev/null) == keep-me ]]"
if runs_for 8; then record PASS "app starts after the downgrade" ""; else record FAIL "app starts after the downgrade" "$(tail -n 3 "$WORK/app.log" | tr '\n' ' ')"; fi
install_from "$NEW_DMG" >/dev/null 2>&1

echo "== Gatekeeper on a downloaded copy (informational) =="
cp "$NEW_DMG" "$WORK/downloaded.dmg"
xattr -w com.apple.quarantine "0081;$(printf '%x' "$(date +%s)");Safari;" "$WORK/downloaded.dmg"
if spctl --assess --type open --context context:primary-signature -v "$WORK/downloaded.dmg" >/dev/null 2>&1; then
  record PASS "Gatekeeper accepts the downloaded image" "signed and notarised"
else
  record SKIP "Gatekeeper accepts the downloaded image" "refused as expected: unsigned test build, needs Developer ID + notarisation"
fi

echo "== maintenance commands and uninstall =="
mkdir -p "$HOME/Library/LaunchAgents"
check "--purge-user-data without --yes changes nothing" bash -c "test -x '$BIN' && ! '$BIN' --purge-user-data >/dev/null 2>&1 && test -d '$DATA'"
purge_removes_data() {
  local out
  [[ -x "$BIN" && -d "$DATA" ]] || { echo "nothing to purge: program or data folder missing"; return 1; }
  out=$("$BIN" --purge-user-data --yes 2>&1)
  [[ ! -e "$DATA" ]] || { echo "left behind: $DATA; $(echo "$out" | tail -n 2)"; return 1; }
}
check "--purge-user-data --yes removes the data folder" purge_removes_data
check "removing Sky.app uninstalls the program" bash -c "test -d '$APP' && rm -rf '$APP' && ! test -e '$APP'"
check "no login item is left behind" bash -c "! ls '$HOME/Library/LaunchAgents' | grep -qi sky"

PASS=$(printf '%s\n' "${RESULTS[@]}" | grep -c '^PASS|' || true)
SKIPPED=$(printf '%s\n' "${RESULTS[@]}" | grep -c '^SKIP|' || true)
echo
echo "passed: $PASS  failed: $FAILED  skipped: $SKIPPED"
if [[ -n "$REPORT" ]]; then
  {
    echo "| Result | Check | Detail |"
    echo "|---|---|---|"
    for r in "${RESULTS[@]}"; do IFS='|' read -r s n d <<<"$r"; echo "| $s | $n | ${d//|/\\|} |"; done
    echo
    echo "Passed $PASS, failed $FAILED, skipped $SKIPPED. Old: $OLD_VERSION, new: $NEW_VERSION."
  } > "$REPORT"
fi
[[ $FAILED -eq 0 ]]

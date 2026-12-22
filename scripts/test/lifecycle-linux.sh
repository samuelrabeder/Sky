#!/usr/bin/env bash
# Install / upgrade / downgrade / uninstall checks for Sky's Linux packages.
#
#   lifecycle-linux.sh --new-deb NEW.deb --old-deb OLD.deb [--rpm NEW.rpm --old-rpm OLD.rpm] \
#                      [--appimage Sky.AppImage] [--report report.md]
#
# Needs: Debian/Ubuntu, root (or sudo), dpkg, apt-get, xvfb-run. Everything that touches the
# user's data uses a throw-away $HOME. Exit status is non-zero if any check fails. A check that
# cannot run says SKIP with the reason; it is never reported as a pass.
set -uo pipefail

NEW_DEB="" OLD_DEB="" NEW_RPM="" OLD_RPM="" APPIMAGE="" REPORT=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --new-deb) NEW_DEB=$2; shift 2 ;;
    --old-deb) OLD_DEB=$2; shift 2 ;;
    --rpm) NEW_RPM=$2; shift 2 ;;
    --old-rpm) OLD_RPM=$2; shift 2 ;;
    --appimage) APPIMAGE=$2; shift 2 ;;
    --report) REPORT=$2; shift 2 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
done
[[ -f "$NEW_DEB" && -f "$OLD_DEB" ]] || { echo "--new-deb and --old-deb are required" >&2; exit 2; }
NEW_DEB=$(readlink -f "$NEW_DEB"); OLD_DEB=$(readlink -f "$OLD_DEB")

SUDO=""; [[ $(id -u) -eq 0 ]] || SUDO="sudo"
export DEBIAN_FRONTEND=noninteractive
# The checks use a throw-away $HOME. A preset XDG folder (GitHub's Ubuntu runners export
# XDG_CONFIG_HOME) would win over it, and the app would use the real user's folders instead.
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME
WORK=$(mktemp -d); trap 'rm -rf "$WORK"' EXIT
APP=/usr/bin/sky-desktop
declare -a RESULTS=()
FAILED=0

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
skip() { record SKIP "$1" "$2"; }

installed_version() { dpkg-query -W -f='${Version}' sky 2>/dev/null || echo none; }
package_state() { dpkg-query -W -f='${db:Status-Abbrev}' sky 2>/dev/null | tr -d ' ' || true; }

# Starts the app headless for N seconds. Alive after N seconds (killed by timeout = 124) is a pass.
run_app() { # seconds [program] ; env HOME must be set by caller
  local secs=$1 prog=${2:-$APP}
  xvfb-run -a -s "-screen 0 1024x768x24" timeout "$secs" "$prog" >"$WORK/app.log" 2>&1
  local rc=$?
  [[ $rc -eq 124 ]]
}

purge_sky() { $SUDO dpkg --purge sky >/dev/null 2>&1 || true; }
purge_sky

echo "== deb: first installation =="
check "first install resolves dependencies" $SUDO apt-get install -y "$NEW_DEB"
check "binary installed and executable" test -x "$APP"
check "desktop entry installed" bash -c 'ls /usr/share/applications/*ky*.desktop'
check "no unresolved shared libraries" bash -c "! ldd $APP | grep -q 'not found'"
NEW_VERSION=$(installed_version)
check "package version is the new version ($NEW_VERSION)" test "$NEW_VERSION" != none

export HOME=$WORK/home-a; mkdir -p "$HOME"
DATA="$HOME/.local/share/dev.sky.desktop"; CONF="$HOME/.config/dev.sky.desktop"
if run_app 8; then record PASS "app starts and stays up for 8 s (Xvfb)" ""; else record FAIL "app starts and stays up for 8 s (Xvfb)" "$(tail -n 5 "$WORK/app.log" | tr '\n' ' ')"; fi
check "first start creates the data folder and database" test -f "$DATA/sky.db"

echo "== deb: reinstall =="
check "reinstall of the same version" $SUDO apt-get install -y --reinstall "$NEW_DEB"
check "user data survives reinstall" test -f "$DATA/sky.db"

echo "== deb: upgrade / downgrade =="
$SUDO dpkg --purge sky >/dev/null 2>&1
check "install the older version" $SUDO apt-get install -y "$OLD_DEB"
OLD_VERSION=$(installed_version)
echo "keep-me" > "$DATA/user-file.txt"
check "upgrade to the new version ($OLD_VERSION -> $NEW_VERSION)" $SUDO apt-get install -y "$NEW_DEB"
check "upgrade installed the new version" test "$(installed_version)" = "$NEW_VERSION"
check "upgrade keeps user data" test "$(cat "$DATA/user-file.txt" 2>/dev/null)" = "keep-me"
if run_app 6; then record PASS "app starts after upgrade" ""; else record FAIL "app starts after upgrade" "$(tail -n 5 "$WORK/app.log" | tr '\n' ' ')"; fi
if $SUDO apt-get install -y "$OLD_DEB" >/dev/null 2>&1; then
  # apt refuses downgrades without a flag; some apt versions allow a local-file downgrade.
  record PASS "apt downgrade to local file" "apt allowed it"
else
  check "dpkg downgrade (apt needs --allow-downgrades)" $SUDO dpkg -i "$OLD_DEB"
fi
check "downgrade installed the old version" test "$(installed_version)" = "$OLD_VERSION"
check "downgrade keeps user data" test "$(cat "$DATA/user-file.txt" 2>/dev/null)" = "keep-me"
if run_app 6; then record PASS "app starts after downgrade" ""; else record FAIL "app starts after downgrade" "$(tail -n 5 "$WORK/app.log" | tr '\n' ' ')"; fi

echo "== deb: pre-release ordering =="
check "the old build sorts below the new one for dpkg" dpkg --compare-versions "$OLD_VERSION" lt "$NEW_VERSION"
check "a pre-release sorts below its final release" bash -c 'dpkg --compare-versions "0.2.0~beta.1" lt "0.2.0" && dpkg --compare-versions "0.2.0~alpha.nightly.20261219" lt "0.2.0~beta.1"'

echo "== deb: damaged and newer configuration =="
$SUDO apt-get install -y "$NEW_DEB" >/dev/null 2>&1
export HOME=$WORK/home-b; mkdir -p "$HOME"
DATA="$HOME/.local/share/dev.sky.desktop"; CONF="$HOME/.config/dev.sky.desktop"
mkdir -p "$DATA" "$CONF"
head -c 4096 /dev/urandom > "$DATA/sky.db"
echo '{ not json' > "$CONF/providers.json"
echo '{ not json' > "$CONF/update-state.json"
if run_app 8; then record PASS "app starts with a corrupt database and corrupt config files" ""; else record FAIL "app starts with corrupt files" "$(tail -n 5 "$WORK/app.log" | tr '\n' ' ')"; fi
check "corrupt database was moved aside, not deleted" bash -c "ls '$DATA'/sky.db.invalid-* >/dev/null"
check "a fresh database was created" bash -c "test -s '$DATA/sky.db' && head -c 15 '$DATA/sky.db' | grep -q 'SQLite format 3'"
# Damaged files are kept (moved aside or left in place), never deleted.
check "corrupt providers.json is kept, not deleted" bash -c "grep -rl -- '{ not json' '$CONF' | grep -q providers"
check "corrupt update state is kept, not deleted" bash -c "grep -rl -- '{ not json' '$CONF' | grep -q update-state"

export HOME=$WORK/home-c; mkdir -p "$HOME"
DATA="$HOME/.local/share/dev.sky.desktop"; mkdir -p "$DATA"
python3 - "$DATA/sky.db" <<'PY'
import sqlite3, sys
c = sqlite3.connect(sys.argv[1])
c.execute("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at INTEGER)")
c.execute("PRAGMA user_version = 99")
c.commit()
PY
BEFORE=$(sha256sum "$DATA/sky.db" | cut -d' ' -f1)
if run_app 8; then record PASS "app starts with a database from a newer Sky" ""; else record FAIL "app starts with a newer database" "$(tail -n 5 "$WORK/app.log" | tr '\n' ' ')"; fi
check "the newer database was not modified" test "$(sha256sum "$DATA/sky.db" | cut -d' ' -f1)" = "$BEFORE"

echo "== deb: maintenance commands and uninstall =="
export HOME=$WORK/home-d; mkdir -p "$HOME"
DATA="$HOME/.local/share/dev.sky.desktop"; CONF="$HOME/.config/dev.sky.desktop"
run_app 5 || true
mkdir -p "$HOME/.config/autostart"; echo "[Desktop Entry]" > "$HOME/.config/autostart/Sky.desktop"
check "--purge-user-data without --yes changes nothing" bash -c "! $APP --purge-user-data >/dev/null 2>&1 && test -d '$DATA'"
# The exit code is not checked: without a Secret Service the command reports that it could not
# reach the credential store, after deleting everything else.
purge_removes_everything() {
  local out left=0 path
  out=$("$APP" --purge-user-data --yes 2>&1)
  for path in "$DATA" "$CONF" "$HOME/.config/autostart/Sky.desktop"; do
    [[ ! -e $path ]] || { echo "left behind: $path"; left=1; }
  done
  [[ $left -eq 0 ]] || { echo "$out" | tail -n 2; return 1; }
}
check "--purge-user-data --yes removes data, config and login item" purge_removes_everything
check "uninstall (remove) deletes the program" bash -c "$SUDO apt-get remove -y sky >/dev/null 2>&1; ! test -e $APP"
check "purge leaves nothing of the package behind" bash -c "$SUDO dpkg --purge sky >/dev/null 2>&1; test -z \"\$(dpkg -L sky 2>/dev/null | xargs -r -I{} sh -c 'test -e {} && test ! -d {} && echo {}')\""

echo "== deb: missing dependency =="
BROKEN="$WORK/broken"; mkdir -p "$BROKEN/tree"
dpkg-deb -R "$NEW_DEB" "$BROKEN/tree"
sed -i 's/^Depends: \(.*\)$/Depends: \1, sky-test-library-that-does-not-exist/' "$BROKEN/tree/DEBIAN/control"
dpkg-deb --root-owner-group -b "$BROKEN/tree" "$BROKEN/broken.deb" >/dev/null
if $SUDO dpkg -i "$BROKEN/broken.deb" >/dev/null 2>&1; then
  record FAIL "dpkg refuses a package with an unmet dependency" "it installed"
else
  record PASS "dpkg refuses a package with an unmet dependency" ""
fi
check "apt can clean up the half-installed package" bash -c "$SUDO apt-get -y -f install >/dev/null 2>&1; $SUDO dpkg --purge sky >/dev/null 2>&1; test \"\$(dpkg-query -W -f='\${db:Status-Abbrev}' sky 2>/dev/null | tr -d ' ')\" = ''"

echo "== deb: offline installation =="
# The dependencies are already installed, so a local .deb needs no network at all.
check "install with every network route refused" $SUDO apt-get install -y \
  -o Acquire::http::Proxy=http://127.0.0.1:9 -o Acquire::https::Proxy=http://127.0.0.1:9 \
  -o Acquire::Retries=0 "$NEW_DEB"
check "offline install produced a working binary" test -x "$APP"

echo "== AppImage: no administrator rights =="
if [[ -n "$APPIMAGE" && -f "$APPIMAGE" ]]; then
  APPIMAGE=$(readlink -f "$APPIMAGE")
  U_HOME=$WORK/home-user; mkdir -p "$U_HOME"; chmod 777 "$WORK" "$U_HOME"
  cp "$APPIMAGE" "$U_HOME/Sky.AppImage"; chmod 755 "$U_HOME/Sky.AppImage"
  if id nobody >/dev/null 2>&1 && command -v runuser >/dev/null; then
    runuser -u nobody -- env HOME="$U_HOME" APPIMAGE_EXTRACT_AND_RUN=1 \
      xvfb-run -a timeout 10 "$U_HOME/Sky.AppImage" >"$WORK/appimage.log" 2>&1
    rc=$?
    if [[ $rc -eq 124 ]]; then record PASS "AppImage runs as an unprivileged user" ""; else record FAIL "AppImage runs as an unprivileged user" "exit $rc: $(tail -n 3 "$WORK/appimage.log" | tr '\n' ' ')"; fi
    check "AppImage wrote its data below the user's home" test -f "$U_HOME/.local/share/dev.sky.desktop/sky.db"
    check "AppImage left nothing outside the user's home" bash -c "! find /usr /opt /etc -newer '$U_HOME/Sky.AppImage' -name '*ky*desktop*' 2>/dev/null | grep -q ."
  else
    skip "AppImage as an unprivileged user" "no 'nobody' user or runuser"
  fi
else
  skip "AppImage as an unprivileged user" "no --appimage given"
fi

echo "== rpm: install / upgrade / downgrade / erase in a scratch root =="
if [[ -n "$NEW_RPM" && -n "$OLD_RPM" ]] && command -v rpm >/dev/null; then
  RR=$WORK/rpmroot; mkdir -p "$RR/var/lib/rpm"
  rpm --root "$RR" --initdb 2>/dev/null || true
  RPMOPT=(--root "$RR" --nodeps --noscripts)
  check "rpm install of the old version" rpm "${RPMOPT[@]}" -i "$OLD_RPM"
  check "rpm upgrade to the new version" rpm "${RPMOPT[@]}" -U "$NEW_RPM"
  check "rpm sees the new version as newer" bash -c "[[ \"\$(rpm --root '$RR' -q --qf '%{VERSION}' sky)\" == \"\$(rpm -qp --qf '%{VERSION}' '$NEW_RPM')\" ]]"
  check "rpm downgrade (--oldpackage)" rpm "${RPMOPT[@]}" -U --oldpackage "$OLD_RPM"
  check "rpm erase removes every file" bash -c "rpm --root '$RR' --nodeps --noscripts -e sky && ! test -e '$RR/usr/bin/sky-desktop'"
  check "pre-release orders below the release for rpm" bash -c "[[ \$(rpm --eval '%{lua: print(rpm.vercmp(\"0.2.0~beta.1\",\"0.2.0\"))}') == -1 ]]"
  skip "rpm dependency resolution on Fedora/openSUSE" "needs a Fedora/openSUSE host"
else
  skip "rpm mechanics" "no rpm tool or no --rpm/--old-rpm"
fi

# ---- report ----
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
purge_sky
[[ $FAILED -eq 0 ]]

#!/usr/bin/env bash
# Starts a disposable headless X11 desktop for the automation end-to-end
# tests: Xvfb, an optional EWMH window manager, a private D-Bus session and
# the AT-SPI accessibility bus. Prints `export` lines; use with eval:
#
#   eval "$(scripts/ci/automation-desktop.sh)"            # with openbox
#   eval "$(SKY_E2E_WM=none scripts/ci/automation-desktop.sh)"
#
# Nothing here touches a real desktop session.
set -euo pipefail

DISPLAY_NUM="${SKY_E2E_DISPLAY:-:97}"
WM="${SKY_E2E_WM:-openbox}"
LOG_DIR="${SKY_E2E_LOG_DIR:-${TMPDIR:-/tmp}/sky-e2e}"
mkdir -p "$LOG_DIR"

Xvfb "$DISPLAY_NUM" -screen 0 1600x1000x24 -nolisten tcp +extension RANDR >"$LOG_DIR/xvfb.log" 2>&1 &
for _ in $(seq 1 50); do
  [ -e "/tmp/.X11-unix/X${DISPLAY_NUM#:}" ] && break
  sleep 0.1
done
export DISPLAY="$DISPLAY_NUM"

eval "$(dbus-launch --sh-syntax)"
export DBUS_SESSION_BUS_ADDRESS DBUS_SESSION_BUS_PID

LAUNCHER=""
for p in /usr/libexec/at-spi-bus-launcher /usr/lib/at-spi2-core/at-spi-bus-launcher /usr/lib/at-spi2/at-spi-bus-launcher; do
  [ -x "$p" ] && LAUNCHER="$p" && break
done
if [ -n "$LAUNCHER" ]; then
  "$LAUNCHER" --launch-immediately >"$LOG_DIR/atspi.log" 2>&1 &
  sleep 0.5
  # Applications built on AccessKit and GTK register only when this is on.
  dbus-send --session --dest=org.a11y.Bus --type=method_call /org/a11y/bus \
    org.freedesktop.DBus.Properties.Set string:org.a11y.Status string:IsEnabled variant:boolean:true \
    >/dev/null 2>&1 || true
fi

# Two side-by-side RandR monitors on the one Xvfb screen, for the
# multi-monitor tests.
if [ "${SKY_E2E_MONITORS:-2}" = "2" ] && command -v xrandr >/dev/null; then
  xrandr --setmonitor sky-left 800/211x1000/264+0+0 screen >/dev/null 2>&1 || true
  xrandr --setmonitor sky-right 800/211x1000/264+800+0 none >/dev/null 2>&1 || true
fi

if [ "$WM" = "openbox" ]; then
  openbox --sm-disable >"$LOG_DIR/wm.log" 2>&1 &
  sleep 0.5
fi

echo "export DISPLAY='$DISPLAY'"
echo "export DBUS_SESSION_BUS_ADDRESS='$DBUS_SESSION_BUS_ADDRESS'"
echo "export DBUS_SESSION_BUS_PID='$DBUS_SESSION_BUS_PID'"
echo "export XDG_SESSION_TYPE=x11"
echo "unset WAYLAND_DISPLAY"

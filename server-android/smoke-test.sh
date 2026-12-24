#!/bin/sh
# Installs the APK on the running emulator, starts the server through the UI,
# and checks that it runs, survives the screen turning off, and stops.
set -eu
APK=$1
P=com.wzp.server

dump() { adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1 || true; adb shell cat /sdcard/ui.xml 2>/dev/null || true; }
fail() {
  echo "FAILED: $1"; dump | tr '>' '\n' | grep -o 'text="[^"]*"' || true
  adb logcat -d | grep -iE "wzp|AndroidRuntime|com.wzp|ForegroundService" | tail -60; exit 1
}
# Wait until the screen shows $1.
expect() {
  for _ in $(seq 1 30); do dump | grep -q "$1" && return 0; sleep 1; done
  fail "'$1' did not appear"
}
tap() {
  b=$(dump | tr '>' '\n' | grep "text=\"$1\"" | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p' | head -1)
  [ -n "$b" ] || fail "no '$1' button"
  set -- $b
  adb shell input tap $((($1 + $3) / 2)) $((($2 + $4) / 2))
}
# UDP 4433 is 0x1151.
listening() { adb shell cat /proc/net/udp /proc/net/udp6 | grep -qi ":1151 "; }

echo "Android $(adb shell getprop ro.build.version.release)"
adb install -r "$APK"
[ "$(adb shell getprop ro.build.version.sdk | tr -d '\r')" -lt 33 ] || adb shell pm grant $P android.permission.POST_NOTIFICATIONS
adb logcat -c || true
adb shell am start -W -n $P/.MainActivity
expect 'text="Stopped"'
tap "Start server"
expect 'text="Running'
expect 'Token  '
listening || fail "UDP 4433 is not open"
adb shell dumpsys activity services $P | grep -q "isForeground=true" || fail "not a foreground service"
echo "OK: running"

adb shell input keyevent KEYCODE_HOME
adb shell input keyevent KEYCODE_SLEEP
sleep 20
listening || fail "stopped with the screen off"
echo "OK: still running with the screen off"

adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard || true
adb shell am start -W -n $P/.MainActivity
expect 'text="Stop server"'
tap "Stop server"
expect 'text="Stopped"'
if listening; then fail "port still open after stop"; fi
echo "OK: stopped"
adb logcat -d | grep -q "FATAL EXCEPTION" && fail "crash in the log"
echo "SMOKE TEST PASSED"

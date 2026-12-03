#!/bin/sh
# Signs in on the UI's login screen with the spike's own generated admin (dev/state/c1/admin.env).
# $1: y of the username field. Tab to the password (the IME may resize the WebView).
d="$(dirname "$0")"; . "$d/../../dev/state/c1/admin.env"
"$d/run" adb shell "input tap 540 ${1:-1116}; sleep 1; input text $C1_USER; input keyevent 61; input text $C1_PASS; input keyevent 66"

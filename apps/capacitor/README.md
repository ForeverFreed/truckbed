# TruckBed for Android

The Android shell: a small app around the web UI that your TruckBed server already serves. It holds a server picker, a native video player (AndroidX Media3) and the pieces Android expects of a media app. It is pre-alpha like the rest of TruckBed, there are no releases, and it has run on an emulator and had a first look on one phone so far ([roadmap](../../docs/roadmap.md#desktop-and-mobile-apps)).

Why it is built this way: [TV and mobile apps load the UI from the server](../../docs/decisions.md#tv-and-mobile-apps-load-the-ui-from-the-server), [Mobile shell: Capacitor](../../docs/decisions.md#mobile-shell-capacitor) and [Android shell](../../docs/decisions.md#android-shell).

## What it does

- **Server picker.** Type an address with or without `http://`; the app tries https first, then http, then http on TruckBed's port 8420. It asks the server who it is before connecting, and warns before using plain http:// with an address outside a home network.
- **The server's own UI** in a WebView, signed in with the same cookie a browser would hold. "Switch server" in the account menu returns to the picker.
- **Native playback.** Media3 plays the stream on a surface below the transparent page, so the UI's own controls sit on top. The server learns what the device decodes and only converts the rest.
- **Android integration.** Media notification and lock-screen controls with title and artwork, playback with the screen off, picture in picture when leaving the app, full screen that hides the system bars and fills the screen with the video (under the camera cutout too), and Back that closes the UI's overlays and player.
- **The tab bar** on a phone is the app's own view below the page, in the UI's colours with the UI's icons: it stays where it is while a page scrolls or is pulled, answers a tap with Android's ripple and a haptic tick, and goes while the keyboard is up. The page decides its tabs, so it follows the server.
- **Full screen on a phone** follows how the phone is held while the player is open: sideways is always full screen, and the button turns the screen (sideways for a wide video, back upright from there). After the button, turning the phone by hand works again once it is held the way the button chose. A tablet's button switches full screen in place.
- **Proof of what plays.** The player's Playback info names the engine ("media3 · android") and the video decoder Android picked, with whether it runs on the device's video hardware.

Not built yet: release signing and a final application ID, an app icon, downloads, casting, surround sound output, subtitle timing for subtitles the player draws, and translations of the picker.

## Layout

| Path | What |
|---|---|
| `www/` | The bundled server picker: the only page that ships in the app |
| `assets/shell.js` | Injected into the server's pages: builds `window.truckbedShell` ([`apps/ui/src/platform/bridge.ts`](../ui/src/platform/bridge.ts)) over the native plugin |
| `types/shell.d.ts` | Types for the two above, taken from the UI's source |
| `test/` | Unit tests for the picker's address rules |
| `android/` | The Android project. `app/src/main/kotlin/truckbed/shell/` has the activity, the plugin (`ShellPlugin.kt`), the player (`PlayerHost.kt`), the window's insets, full screen and the screen's turning (`Screen.kt`), the tab bar (`TabBar.kt`) and the media session service |
| `build.sh` | Builds the APK inside the toolchain container |

The files `cap sync` writes into `android/` (`capacitor.settings.gradle`, `app/capacitor.build.gradle`, the copied `www/`) are build output and not committed; `build.sh` runs it before every build.

## Building and running

Everything runs in containers through [`dev/android`](../../dev/android); nothing is installed on the host.

```sh
dev/truckbed image          # the dev image, which the Android one builds on
dev/android image           # JDK and Android SDK
dev/android build           # -> apps/capacitor/android/app/build/outputs/apk/debug/app-debug.apk
```

Install that APK on a device with `adb install -r`, or try it on the headless emulator (needs `/dev/kvm`):

```sh
dev/truckbed ui && dev/truckbed cargo build -p truckbed-server
dev/android image emulator  # adds the emulator and a system image
dev/android server          # a throwaway server with the sample libraries on 127.0.0.1:8421
dev/android emulator
dev/android install
dev/android adb shell am start -n io.github.foreverfreed.truckbed.preview/truckbed.shell.MainActivity
```

In the emulator the throwaway server's address is `10.0.2.2:8421`, and its admin's sign-in is in `dev/state/android/admin.env`. `dev/android adb exec-out screencap -p > shot.png` takes a screenshot. A debug build's WebView can be inspected from a desktop Chromium's `chrome://inspect`, and `adb logcat -s TruckBedShell` shows the player's calls and events.

`dev/android build assembleRelease` builds the minified release APK, unsigned.

## Checks

`dev/truckbed check` type-checks `assets/shell.js` and the picker against the UI's bridge and player types (a bridge change the shell doesn't follow fails there) and runs the tests in `test/`. It doesn't build the APK: run `dev/android build` after changing anything under `android/`.

## How the pieces talk

- **Page to native:** Capacitor plugin calls (`Capacitor.Plugins.TruckBedShell`). The picker uses `probe`, `connect` and `server`; `shell.js` uses `player`, `toggleFullscreen`, `pipHint`, `changeServer` and `tabBar`.
- **Native to page:** the plugin's `player` event carries the player's whole state and the `Player` events that just happened, on every change and four times a second while playing. Its `safeArea` event carries the insets the page must keep clear of, its `fullscreen` event whether full screen is on, and its `tab` event a tap on the tab bar.
- **Screen edges:** the window reaches the screen's edges. Outside full screen native code pads the page and the video clear of the system bars and the cutout, and the page's insets are zero. In full screen nothing is padded, and the cutout's insets go to the page (`ShellBridge.safeArea`), so only its controls move.
- **Which pages get the bridge:** only pages of the chosen server's origin. Links to other sites open in the browser.
- **Sign-in and streams:** the WebView holds the session cookie. Media3 can't send it, so the UI asks the server for a stream token per playback (`ShellBridge.streamToken`); artwork for the notification is fetched natively with the WebView's cookie.
- **Switching servers** restarts the activity, because Capacitor fixes the app's origin when the activity is created.

# LAN server (Android app)

**WarzonePhone Server** runs the WZP relay on an Android phone or tablet, like
a small Mumble server: voice rooms, direct-call signaling and the fallback path
for files, for everyone on the same network. No VM, Docker or internet needed.

## Use it

1. Install `WarzonePhoneServer_<version>_android.apk` (Android 8.0 or newer,
   64- or 32-bit ARM) on the device that stays home, and tap **Start server**.
2. Tap **Allow running with the screen off**. Leave the device on a charger.
3. On every other device, in WarzonePhone's **Settings**, paste the pairing
   link into **Relay address** and save. (Or type the address and token.)
4. Use the **Calls** tab; everyone in the same room hears each other.

The device can also be the network itself: turn on its Wi-Fi hotspot and start
the server.

## Good to know

- **Address changes.** The pairing link contains the device's IP address. If
  the router hands out a new one, clients stop connecting. Reserve the address
  in the router's DHCP settings.
- **Access.** The server always requires its token. Anyone with the pairing
  link has it. *New access token* (while stopped) locks everyone out until they
  pair again.
- **Privacy.** Files are end-to-end encrypted. Voice is encrypted between each
  device and the server, but the server can hear it.
- **Contacts and files.** Finding contacts uses iroh, not this server. On a
  network without internet, contacts are found by mDNS, which some routers
  block between Wi-Fi clients ("AP/client isolation"). Isolation also blocks
  the server itself.
- **From outside.** The server only listens; it does not open the router. To
  reach it from the internet, forward UDP 4433 to it. A relay on a VPS
  ([ADMINISTRATION.md](ADMINISTRATION.md)) is the better choice for that.

## How it is built

| Part | Role |
|---|---|
| `crates/wzp-relay/src/server.rs` | The relay itself: `server::run(options, shutdown, on_ready)`. The `wzp-relay` binary only parses arguments. |
| `crates/wzp-lan-server` | `LanServer::start/status/stop`, token, pairing link, QR code, and the JNI bindings. Has its own tokio runtime, so stopping it ends everything. |
| `server-android/` | One activity and one foreground service (`specialUse`, wake lock, Wi-Fi lock). Plain Java, no dependencies. |
| `.github/workflows/release-android-server.yml` | Builds, signs and attaches the APK to releases. |

The same crate could back a "host a server" button in the desktop app.

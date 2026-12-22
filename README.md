# litra-studio

A small macOS CLI to control a **Logitech Litra** light (Glow / Beam / Beam LX)
and make it **follow your webcam** — the light turns on automatically when any
camera starts a call or session, and off when it stops.

Built in Rust using direct macOS **IOKit** HID calls for the light and
event-driven **CoreMediaIO** property listeners for webcam detection (no
`litra`/`hidapi` crates, zero polling, explicit autorelease pool draining).

## Install

```sh
./install.sh
```

This builds with `cargo install` (dropping the binary in `~/.cargo/bin`, already
on PATH), creates the `lon`/`loff`/`lst` aliases, and registers the background
agent. Options:

```sh
./install.sh --no-aliases    # skip the lon/loff/lst symlinks
./install.sh --no-service    # skip the launchd background agent
```

Or do just the binary by hand — portable to any machine with Rust:

```sh
cargo install --path .
```

## Manual control

```sh
litra-studio on                 # turn the light on
litra-studio off                # turn it off
litra-studio toggle             # toggle
litra-studio brightness 60      # brightness as a percentage (0-100)
litra-studio brightness 200 --lumen   # or raw lumens
litra-studio temperature 4500   # colour temperature in Kelvin (2700-6500)
litra-studio temp 5600          # 'temp' is an alias
litra-studio status             # show power / brightness / temperature
litra-studio devices            # list connected Litra lights and cameras
```

### Short aliases

The binary is multi-call aware — invoked under a different name (via symlink) it
maps to a subcommand:

```sh
lon      # = litra-studio on
loff     # = litra-studio off
lst      # = litra-studio status
```

Create them with:

```sh
for a in lon loff lst; do ln -sf ~/.local/bin/litra-studio /opt/homebrew/bin/$a; done
```

Extra arguments still pass through, e.g. `lon --serial 2616FE41MF08`.

If you have more than one Litra connected, target one with its serial number
(get it from `litra-studio devices`):

```sh
litra-studio --serial 2616FE41MF08 on
```

## Follow the webcam

Run it in the foreground:

```sh
litra-studio watch
```

Useful flags:

| Flag | Meaning |
|------|---------|
| `--camera <text>` | Only react to a camera whose name contains this text, e.g. `--camera acer`. Otherwise reacts to *any* camera. |
| `--brightness <0-100>` | Brightness to set when the light comes on. |
| `--temperature <K>` | Colour temperature to set when the light comes on. |
| `--interval <ms>` | Accepted for compatibility; `watch` is now event-driven and ignores this flag. |
| `--no-off` | Leave the light alone when the camera stops (don't auto-off). |

If a call is already in progress when `watch` starts, it turns the light on
immediately. It never forces the light *off* at startup — only a real
camera-off event does that.

`watch` keeps the light in sync with the camera even as hardware comes and
goes, which matters when you move between desks (e.g. office ↔ home):

- If the camera turns on before a light is connected — just moved, or woke from
  sleep — it waits with zero polling and turns the light on as soon as IOKit
  reports a matching light connecting.
- If you plug in a *different* light while the camera is already running, the
  IOKit hot-plug callback switches it on immediately to match.
- Your own manual on/off between those events is left alone, so you can still
  override the light during a call.

## Run it automatically in the background

Install a launchd LaunchAgent that runs `watch` at login:

```sh
litra-studio service install                    # react to any camera, on/off only
litra-studio service install --camera acer --brightness 70 --temperature 4000
litra-studio service status                     # is it installed / running?
litra-studio service uninstall                  # stop and remove it
```

Whatever `watch` flags you pass to `service install` are baked into the agent.
Logs go to `~/Library/Logs/litra-studio.log`.

## Notes & gotchas (macOS)

- **Rebuilding while the agent runs:** overwriting the installed binary while the
  launchd agent has it mapped triggers a macOS code-signing kill (`Killed: 9`).
  Stop the agent first:
  ```sh
  litra-studio service uninstall
  cp target/release/litra-studio ~/.local/bin/litra-studio
  litra-studio service install
  ```
- **Logitech G HUB / Logi Options+** can coexist — this tool talks to the light
  over the same HID interface and does not need them.
- Webcam detection uses `kCMIODevicePropertyDeviceIsRunningSomewhere`, which is
  true whenever *any* app is streaming from a camera (Zoom, FaceTime, Meet,
  Photo Booth, etc.). Virtual cameras (e.g. OBS) count as cameras too — use
  `--camera` to scope to your physical webcam if that matters.

## Performance & design constraints

The background `watch` agent is designed to sit idle at near-zero cost. When
changing it, preserve these targets and invariants:

- **Target budget:** ~4 MB flat physical footprint, `0.0%` idle CPU, `0` idle
  wakeups/sec, and `0` leaked bytes.
- **Zero polling:** block in `CFRunLoopRun()`; react only to CoreMediaIO
  property listeners and `IOHIDManager` matching/removal callbacks (no sleep
  loops or periodic HID re-scans).
- **Scoped HID matching:** keep `litra`/`hidapi` removed and do not do broad
  `hid_enumerate(0, 0)` scans. `IOHIDManager` must match strictly on Logitech
  `VendorID` (`0x046d`), supported `ProductID`s, and `DeviceUsagePage`
  (`0xff43` — not `PrimaryUsagePage`, which is `12` on Litra Glow).
- **Drain autorelease pools:** wrap every IOKit/CoreMediaIO callback running on
  the raw `CFRunLoop` thread in `cf::autoreleasepool`
  (`objc_autoreleasePoolPush`/`Pop`) so macOS Objective-C objects never leak.
- **Thread-safe CMIO callbacks:** CoreMediaIO invokes
  `CMIOObjectPropertyListenerProc` on a background thread. Keep it
  allocation-free and marshal work onto the main `CFRunLoop` via
  `CFRunLoopSource`.
- **No reader threads:** only attach an input report callback on a private
  `CFRunLoopMode` for one-shot reads (`status`, `toggle`, `devices`).

Verify the running agent after changes:

```sh
PID=$(launchctl list | awk '/com\.litra-studio\.autotoggle/{print $1}')
top -l 3 -s 5 -pid "$PID" -stats pid,command,cpu,time,th,mem,idlew,csw,power
vmmap -summary "$PID" | grep "Physical footprint"
leaks "$PID"
```

## How it fits together

| File | Responsibility |
|------|----------------|
| `src/cf.rs` | Minimal CoreFoundation and Objective-C autorelease pool FFI helpers. |
| `src/cli.rs` | Command-line surface (clap). |
| `src/light.rs` | Direct IOKit HID driver for Logitech Litra lights. |
| `src/camera.rs` | CoreMediaIO FFI: enumerate cameras, is-any-running, property listeners. |
| `src/watch.rs` | Event-driven `CFRunLoop` watcher tying camera & hot-plug events to lights. |
| `src/service.rs` | Install/remove the launchd LaunchAgent. |

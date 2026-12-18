# Fork notes: G502 X PLUS on Linux (COSMIC / Wayland)

This fork of OpenLogi adds what a Logitech **G502 X PLUS** (Lightspeed receiver,
`wpid 4099`) needs on a Linux desktop. It is kept separate from `README.md` so
upstream merges stay clean. **Personal use only**: it pulls in a GPL-3.0
dependency (see below), so it is not upstreamable as-is.

## What is different from upstream

- **Extra buttons** via the `0x8110` spy (upstream PR #1350): back, forward,
  DPI shift key, DPI up (G8) / down (G7), profile cycle.
- **Wheel tilt left/right** can be remapped (`WheelTiltLeft`, `WheelTiltRight`).
- **GUI**: a G502-shaped drawing with matching button hotspots, including the
  two tilt zones (`crates/openlogi-desktop/src/features/mouse/g502.rs`). Binding
  an arbitrary key uses the original recorder in the button picker.
- **Per-app profiles on COSMIC**: a `cosmic-toplevel` frontmost-window backend
  (`crates/openlogi-hook/src/linux/foreground/cosmic_toplevel.rs`), because `cosmic-comp`
  does not offer the wlroots foreign-toplevel protocol. Profile keys are the
  Wayland `app_id` (e.g. `org.mozilla.firefox`), not the X11 `WM_CLASS`.

## The G502 pages

The window starts on a connected G502 X PLUS, which has its own dark layout (theme `G502 Dark`): an icon
rail, the controls on the left and the product photo on the right. Other
devices and the home screen keep the theme picked in Settings. Settings live in
the same `config.toml` as before.

- **Toggle / Repeat** (Keys page of a button): hold a chord until the next
  press, or tap it every 50 ms while the button is held. A toggled chord is let
  go when another application comes to the front.
- **G-Shift**: bind a button to G-Shift; while it is held the others run their
  assignment from the G-Shift layer (`gshift_bindings`, `per_app_gshift`).
- **DPI per app** (Pointer page, `per_app_dpi`): applied while that application
  is in front.

A config that uses one of these three cannot be read by an older build.

## DPI, report rate and lighting stay put

The extra buttons need the mouse in Host mode. Leaving Host mode reloads the
mouse's onboard profile, which brings back its own DPI (1200 out of the box),
report rate and lighting. Two things keep the values from `config.toml` in
place:

- **Switching applications** changes the spied buttons in place (only the
  `0x8110` mapping is rewritten), so the mouse never leaves Host mode. Before,
  every switch between apps with different side-button bindings restarted
  capture and dropped the mouse back to 1200 DPI.
- **When capture does restart** (agent start, a new device, a change that
  needs a fresh arm), the agent sees the mouse leave its onboard profile and
  writes the saved DPI, report rate and lighting again, about three seconds
  later.

To check the live value:
`openlogi api dpi --device "slot 1 on receiver <RECEIVER>"` (the id comes from
`openlogi api devices`).

## Install (Arch / CachyOS, systemd)

```sh
sudo pacman -S --needed rustup base-devel pkgconf systemd-libs
rustup default stable
git clone -b master https://github.com/simonkr-hash/OpenLogi
cd OpenLogi
sh packaging/linux/install-fork.sh
```

The script stops running instances, offers to remove a pacman package that owns
`/usr/bin/openlogi-agent`, builds the four binaries, runs `install.sh
--prefix=/usr` and enables `openlogi-agent.service` for your user. The first
build takes about ten minutes. Your config in `~/.config/openlogi` is not
touched. Remove everything with `sh packaging/linux/uninstall.sh`.

Status: the script has been run end to end on CachyOS (COSMIC, Wayland) with a
G502 X PLUS; the agent starts at login and the GUI opens from the menu.

## Update

The checkout is the source of truth, so updating is a rebuild and reinstall
(incremental after the first build, config untouched):

```sh
cd ~/OpenLogi && sh packaging/linux/install-fork.sh
```

Pull first if the change came from the remote: `git pull --ff-only`.

## Games through Lutris / Proton

Lutris starts every game through `umu-run`, so all their windows share the
class `steam_app_default`. For such a window the profile identifier is the
lower-cased Windows path of its executable, read from `_NET_WM_PID` and
`/proc/<pid>/cmdline` (`crates/openlogi-hook/src/linux/foreground/wine.rs`).
Key the profile by `exe:<filename>`:

```toml
[devices."unit:8cee02c3".per_app_bindings."exe:wow.exe".DpiShift]
CustomShortcut = "6"
```

Steam games with their own id (`steam_app_2679100`) keep that class as key.

## Useful details

- The agent reads its log level from `OPENLOGI_LOG` (not `RUST_LOG`):
  `OPENLOGI_LOG=debug openlogi-agent`.
- To see which window backend was chosen:
  `OPENLOGI_LOG=debug openlogi-agent 2>&1 | grep -i frontmost` should show
  `using 'cosmic-toplevel' backend` on COSMIC.
- A distro package and this build use different protocol versions; do not run
  both. The install script removes the package for that reason.
- `OPENLOGI_LOG=debug` shows `capture spec followed in place` on an app switch
  and `device left its onboard profile — re-applying its settings` when a
  restart needs the settings written again.

## Known limits

- The mouse drawing is hand-made and approximate.
- Custom shortcuts support letters, digits, most punctuation, F1-F24, the
  navigation block and arrows. No numpad, Insert, Print or a bare Super key.
- The settings app reads your keyboard layout (COSMIC `xkb_config`,
  `XKB_DEFAULT_*`, or `/etc/default/keyboard`) so recording and showing a
  shortcut follow what your keys print: `ü ä ö ß < #` work on a German layout
  and Z/Y are not swapped. `config.toml` stays layout-neutral: `ü` is stored as
  its US key name `[`, so it keeps meaning the same physical key.
- The COSMIC backend binds `zcosmic_toplevel_info_v1` at version 1 (deprecated
  but working). If COSMIC drops it, move to the version 2+ flow with
  `ext_foreign_toplevel_list`.
- Left, right and middle click are not remappable (lock-out risk).

## Licence note

`cosmic-protocols` is GPL-3.0-only. Builds of this fork are therefore
effectively GPL-3.0. Before sending anything upstream, replace it (for example
with bindings generated from the protocol XML) or drop the COSMIC backend.

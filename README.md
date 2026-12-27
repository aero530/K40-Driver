# K40-Driver

A Linux driver for the Huion Keydial Remote K40, a shortcut remote with eight keys, two dials,
two preset buttons and a screen that shows key labels. It is developed on Fedora 45 with KDE
Plasma.

This is an independent project. It is not affiliated with, endorsed by or supported by Huion.

![The configuration window](docs/screenshots/main-window.png)

It consists of:

- `k40d`, a daemon that runs as a systemd user service and turns the remote's keys and dials
  into keyboard, mouse and media input
- `k40-config`, a graphical configuration application
- `k40ctl`, a command line tool

## Supported and not supported

| | |
|---|---|
| USB cable | supported |
| Bluetooth | supported |
| 2.4 GHz dongle | **not supported** |
| Screen brightness | **not supported** by the device firmware |
| Key combinations, macros, mouse buttons, scrolling, media keys | supported |
| Labels and group names on the screen | supported, up to 6 groups |
| Sleep time and screen rotation | supported |

Bindings are kept on the PC. The remote only shows the labels, so its keys do what you
configured only while `k40d` is running on that computer.

## Install

### As an RPM (Fedora 45)

From a clone of this repository:

```sh
sudo dnf install git rpm-build rpmdevtools
sudo dnf builddep packaging/k40-driver.spec
rpmdev-setuptree
git archive --prefix=k40-driver-0.1.1/ -o ~/rpmbuild/SOURCES/k40-driver-0.1.1.tar.gz HEAD
rpmbuild -bb packaging/k40-driver.spec
sudo dnf install ~/rpmbuild/RPMS/$(uname -m)/k40-driver-0.1.1-*.rpm
```

The build downloads Rust crates, so it needs network access. `git archive` packages the last
commit, not uncommitted changes.

To remove it: `sudo dnf remove k40-driver`.

### By hand

```sh
sudo dnf install rust cargo gcc gcc-c++ clang lld qt6-qtbase-devel qt6-qtdeclarative-devel
sudo dnf install bluez kf6-qqc2-desktop-style    # Bluetooth, and the Plasma look

RUSTFLAGS="-Clinker=clang -Clink-arg=-fuse-ld=lld" cargo build --release --locked

sudo install -Dm755 -t /usr/local/bin target/release/{k40d,k40ctl,k40-config}
sudo install -Dm644 -t /etc/udev/rules.d data/70-k40.rules
sudo install -Dm644 -t /etc/systemd/user data/k40d.service
sudo install -Dm644 -t /usr/local/share/applications data/org.k40.K40Config.desktop
sudo install -Dm644 -t /usr/local/share/icons/hicolor/scalable/apps data/org.k40.K40Config.svg
sudo modprobe uinput && sudo udevadm control --reload && sudo udevadm trigger
```

Do not keep both kinds of install: files in `/usr/local/bin`, `/etc/udev/rules.d` and
`/etc/systemd/user` take precedence over the RPM's.

## First run

1. Enable and start the driver, as your normal user (not with `sudo`):

   ```sh
   systemctl --user daemon-reload
   systemctl --user enable --now k40d
   ```

   Each user who wants to use the remote does this once. With several users logged in, it works
   for the one at the screen.

2. Connect the remote. With a USB cable, plug it in (unplug and replug it if it was already
   connected during installation). For Bluetooth:

   1. **Unplug the USB cable.** The remote will not pair while it is plugged in.
   2. Hold the left preset button (the one with the Bluetooth icon) until the remote is in
      pairing mode.
   3. Open the Bluetooth settings of your desktop (System Settings > Bluetooth in Plasma), add
      a device and choose "Keydial Remote-…".

3. Check that it is found:

   ```sh
   k40ctl status
   ```

## Configure

### With the application

Start "K40 Configuration" from the application menu, or run `k40-config`.

- Click a key, preset button or dial in the picture and choose its action on the right.
  For keys you can also set the label shown on the remote's screen.
- For a dial, **Function** lists ready-made pairs of actions such as zoom, brush size, scroll
  and volume. These are the dial functions of Huion's Windows driver; see
  [docs/presets.md](docs/presets.md).
- Add, remove, reorder and rename groups on the left, and set sleep time and screen rotation.
  **+** adds an empty group or one of the built-in ones: General presets, Photoshop1,
  Photoshop2, Media and Browser.
- Press **Apply** to save and use the changes. **Revert** discards them.

Applying rewrites the config file. The comment block at the top is kept; other comments are
not.

### With the config file

The file is `~/.config/k40/config.toml` (under `$XDG_CONFIG_HOME` if that is set). `k40d`
creates it on first run with the three groups Huion's Windows driver starts out with: General
presets, Photoshop1 and Photoshop2. After editing it, run
`k40ctl reload`. If the file has mistakes, the driver keeps its current settings and
`k40ctl status` lists what is wrong.

An excerpt of the default file, showing the first group:

```toml
[device]
# Leave these out to keep whatever the device is set to.
# sleep_minutes = 30   # 15, 30 or 60
# rotation = 1         # 1 to 4

[preset_buttons]
previous = { group = "previous" }
next = { group = "next" }

[[groups]]
name = "General presets"
keys = [
    { label = "Undo", action = { key = "ctrl+z" } },
    { label = "Backspace", action = { key = "backspace" } },
    { label = "Copy", action = { key = "ctrl+c" } },
    { label = "V", action = { key = "v" } },
    { label = "Paste", action = { key = "ctrl+v" } },
    { label = "B", action = { key = "b" } },
    { label = "Space", action = { key = "space" } },
    { label = "E", action = { key = "e" } },
]
[groups.dials]
outer_cw = { scroll = "up" }
outer_ccw = { scroll = "down" }
inner_cw = { key = "alt+f13" }
inner_ccw = { key = "alt+f14" }
```

Keys 1, 3, 5, 7 are down the left side of the screen and 2, 4, 6, 8 down the right. There can
be up to 6 groups. Names and labels can be up to 28 characters; the screen may show fewer.

| Action | Meaning |
|---|---|
| `{ key = "ctrl+shift+z" }` | held as long as the key is held |
| `{ macro = ["ctrl+k", 50, "ctrl+s"] }` | key presses in order; numbers are delays in ms |
| `{ mouse = "left" }` | `left`, `right`, `middle`, `side`, `extra`, `back`, `forward` |
| `{ scroll = "up", amount = 3 }` | `up`, `down`, `left`, `right`; `amount` defaults to 1 |
| `{ scroll = "up", with = "ctrl" }` | the wheel while keys are held, for example to zoom |
| `{ media = "play-pause" }` | also `next-track`, `volume-up`, `mute` and others |
| `{ group = "next" }` | `next`, `previous` or a group number |
| `"none"` | nothing |

Key names are positions on a US keyboard: letters, digits, `f1`–`f24`, `enter`, `esc`, `tab`,
`space`, `up`, `pageup`, `minus`, `equal`, `comma`, `kp0`–`kp9` and so on. Use `equal` for the
`+`/`=` key.

## k40ctl

| Command | Does |
|---|---|
| `k40ctl status` | show connection, firmware, battery, groups and config errors |
| `k40ctl group 2` | switch to group 2 (also `next`, `prev`) |
| `k40ctl reload` | re-read the config file and set up the device again |
| `k40ctl monitor` | print key, dial and state changes until interrupted |
| `k40ctl probe` | read device information directly, without the daemon |

## Troubleshooting

Start with the driver's state and log:

```sh
systemctl --user status k40d
journalctl --user -u k40d -b
```

For more detail, stop the service and run `RUST_LOG=debug k40d` in a terminal.

### Permission errors

The udev rule `70-k40.rules` gives the user logged in at the local seat access to the remote
and to `/dev/uinput`. It does not apply to SSH sessions.

If the log says it cannot open `/dev/uinput` or cannot open the remote:

```sh
sudo udevadm control --reload
sudo modprobe uinput
sudo udevadm trigger
```

Then unplug and replug the remote and run `systemctl --user restart k40d`. If that does not
help, reboot. Without access to `/dev/uinput` the driver stops with exit status 77 and is not
restarted automatically.

### Device not found

- Run `k40ctl probe`.
- Over USB, `lsusb -d 256c:2002` should list the remote. If it does not, try another cable or
  port; some cables only charge.
- The 2.4 GHz dongle does not work. Use the cable or Bluetooth.

### Bluetooth

- It will not pair while the USB cable is plugged in.
- The remote has to be paired and awake. Press a key to wake it.
- The remote sleeps after a while without use. The key press that wakes it does nothing else;
  wait a second or two for it to reconnect, then press again.
- If it no longer connects, remove it in the Bluetooth settings and pair it again.
- The remote is also an ordinary Bluetooth keyboard and mouse with built-in shortcuts. While
  `k40d` is connected it hides these from other programs. If it types its built-in shortcuts,
  check that `k40d` is running and that `grab_input` is not set to `false` under `[bluetooth]`
  in the config file.

### Keys do nothing after stopping the driver

The driver switches the remote into a mode in which it only reports to the driver, so without it
the keys may do nothing. Start the driver again. To use the remote's built-in shortcuts instead,
disconnect or power it off and reconnect.

## How it works

`k40d` reads the remote's vendor reports (through hidraw over USB, through BlueZ over
Bluetooth), looks up what the pressed key or turned dial is bound to, and sends that through a
virtual input device (uinput). It writes the group name and key labels to the screen. It
offers a D-Bus service, `org.k40.K40d`, on the session bus, which `k40ctl` and `k40-config`
use.

The device protocol was worked out by observation and is described in
[docs/protocol.md](docs/protocol.md).

## License

Either of [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.

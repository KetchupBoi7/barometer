<img src="docs/icon.png" width="72" alt="">

# barometer

CPU, GPU, RAM and VRAM on the Windows 11 taskbar, with temperatures and history
graphs. A single small app, written in Rust.

![The widget on a dark taskbar: CPU and GPU use with temperatures and graphs, then RAM and VRAM with bars](docs/widget.png)

barometer is a standalone port of the Windhawk mod
[Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info).
It aims for the same widget and the same settings without needing Windhawk.

> **Status:** early development. Two things have only been tested with stand-ins:
> taskbars at the top and sides, and reading temperatures from HWiNFO.

## Installing

barometer is one file, `barometer.exe`, for 64-bit Windows 11. There is no
installer, and it needs no admin rights.

1. Get `barometer.exe` from the [releases](../../releases), or
   [build it yourself](#building).
2. Put it in a folder where it can stay, and start it.
3. To have it start by itself, right-click its icon in the notification area and
   choose **Start with Windows**.

The file isn't signed, so Windows may warn you the first time you start it.

To remove it, turn off **Start with Windows**, choose **Exit**, then delete
`barometer.exe` and the folder `%APPDATA%\barometer`.

### Updating

The **App** page of the settings shows the version. **Check for updates** there asks
GitHub for a newer one, and **Update now** installs it: barometer compares the
download with the checksum GitHub lists, tries it out, takes its place and restarts.
Settings are kept. barometer never goes online unless you press that button.

Version 0.1.0 can't do this yet. To update it, choose **Exit** and replace
`barometer.exe` with the new one.

## Using it

The widget appears on the taskbar, and an icon in the notification area. Windows
may first put the icon behind the `^` arrow. Click it for settings, or right-click
it for **Move widget**, **Start with Windows** and **Exit**. Starting
`barometer.exe` a second time also opens the settings.

![The settings window, with a live preview of the widget at the top](docs/settings.png)

There are four layouts. When space is short, the widget goes to a smaller one by
itself:

![The four layouts: full with network speed, without graphs, compact in two rows, and compact in one row](docs/layouts.png)

Changes apply immediately. They are stored in `%APPDATA%\barometer\config.toml`,
which can also be edited by hand; the names match the original mod's settings.
A value that can't be used falls back to its default, and the settings window
keeps a copy of such a file before it saves over it.

### CPU temperature

Windows itself has no reliable CPU temperature, so the widget may show `--°C`.
With [HWiNFO](https://www.hwinfo.com) running and its **Shared Memory Support**
turned on, barometer finds the temperature there. The GPU temperature needs
nothing extra.

### Options

| Option | |
|---|---|
| `--settings` | Open only the settings window |
| `--config FILE` | Use another settings file |
| `--readings [COUNT]` | Print sensor readings instead of showing the widget |
| `--verbose` | Print what the widget is doing |
| `--version` | Print the version |

## Moving the widget

Choose **Move widget** in the tray menu, **Move it now** in the settings, or press
a hotkey you set there. Then drag the widget to any free place on any taskbar, or
use the keyboard.

![The widget with a blue frame while it is being moved, and a note that lists the keys](docs/moving.png)

| Key | |
|---|---|
| Arrow keys | Move it. Buttons in the way are skipped |
| Ctrl + arrow keys | Move it by single pixels |
| Tab | Go to the next monitor |
| Home | Go back to what the settings say |
| Enter, or a click elsewhere | Keep the new place |
| Esc, or a right-click | Cancel |

Dropped right before the Start button, after the app buttons or beside the
notification area, it stays next to that when it moves. The settings offer the
same places:

![The Position page of the settings](docs/settings-position.png)

- **Several monitors:** the widget can be on one taskbar or on all of them, and it
  remembers a place for each monitor. If its monitor is unplugged, it waits on the
  main one and returns later.
- **No room:** it first shrinks, then uses a smaller layout, and at last shows only
  CPU and GPU. If nothing fits, it hides, and the tray icon and the settings say so.
- **Taskbar at the left or right:** the readings are stacked in a column that fits
  the taskbar's width, with or without labels:

  ![A narrow and a wide column of readings](docs/side.png)

Places are stored in `%APPDATA%\barometer\config.positions.toml`. Changing the
place or distance in the settings replaces them.

## Width

The **Position** page has three ways to decide how wide the widget is:

- **Set it here:** any width from 0 to 800. As it gets narrower, the widget leaves
  out the graphs, then memory sizes, then RAM and VRAM, then temperatures and at last
  the names. At 0 it is hidden.
- **Fit what it shows:** no wider than the text needs, with graphs as long as you
  like.
- **Match the clock and tray icons:** as wide as they are, for a taskbar with centred
  apps, or a little wider or narrower than that. This works on each monitor by
  itself: where there is only a clock, the widget shows just CPU and GPU.

The space between the columns and at both ends can be changed too.

## Building

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```
cargo build --release
```

The program is then in `target\release`.

## Differences from the mod

- **Reserve space before the Start button** and **Reserved space gap** are not
  available. They move the Start button, which only code running inside Explorer
  can do.
- Taskbar Styler themes are not supported.
- While moving the widget, clicking elsewhere keeps the new place. The mod discards
  it.
- The width can go below 330. The **Place** setting, the other ways to set the width,
  the spacing and the column for taskbars at the side are new.
- The interface is in English only.

## Credits

- [Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info)
  by Yevhenii Starychenko (GPL-3.0): the original design, layout rules, settings
  and sensor logic that this project ports.
- Michael Maltsev ([m417z](https://github.com/m417z)) (GPL-3.0): the D3DKMT GPU
  temperature technique used by the original mod.

barometer is an independent project. It is not affiliated with Windhawk or the
authors above.

## Licence

[GPL-3.0](LICENSE), the same licence as the original mod.

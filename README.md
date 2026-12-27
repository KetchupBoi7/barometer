# barometer

CPU, GPU, RAM and VRAM on the Windows 11 taskbar, with temperatures and history
graphs. A single small app, written in Rust.

> **Status:** early development. Everything described here works, but there is no
> installer yet. Taskbars at the top and sides were tested with a stand-in window,
> not with the real taskbar.

barometer is a standalone port of the Windhawk mod
[Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info).
It aims for the same widget and the same settings without needing Windhawk.

## Using it

Start `barometer.exe` and the widget appears on the taskbar, with an icon in the
notification area (Windows may first put it behind the `^` arrow). Click the icon
for settings. Right-click it for **Move widget**, **Start with Windows** and
**Exit**. Starting `barometer.exe` a second time also opens the settings.

The settings window shows a live preview of the widget, and leaves out settings
that do nothing at the moment.

Changes apply immediately. They are stored in `%APPDATA%\barometer\config.toml`,
which can also be edited by hand; the names match the original mod's settings.
A value that can't be used falls back to its default, and the settings window
keeps a copy of such a file before it saves over it.

**Start with Windows** adds an entry for the current user only and needs no admin
rights. It also shows up in Task Manager's list of startup apps.

| Option | |
|---|---|
| `--settings` | Open only the settings window |
| `--config FILE` | Use another settings file |
| `--readings [COUNT]` | Print sensor readings instead of showing the widget |
| `--verbose` | Print what the widget is doing |

## Moving the widget

Choose **Move widget** in the tray menu, **Move it now** in the settings, or press
a hotkey you set there. Then drag the widget to any free place on any taskbar, or
use the keyboard:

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
same places.

- **Several monitors:** the widget can be on one taskbar or on all of them, and it
  remembers a place for each monitor. If its monitor is unplugged, it waits on the
  main one and returns later.
- **Taskbar at the left or right:** the readings are stacked in a column that fits
  the taskbar's width, with or without labels.
- **Even ends:** **Match the clock and tray icons** makes the widget as wide as they
  are, for a taskbar with centred apps. The text can get slightly smaller, and
  details that still don't fit are left out.
- **No room:** it first shrinks and then uses a smaller layout. If nothing fits, it
  hides, and the tray icon and the settings say so.

Places are stored in `%APPDATA%\barometer\config.positions.toml`. Changing the
place or distance in the settings replaces them.

## Building

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```
cargo build --release
```

## Differences from the mod

- **Reserve space before the Start button** and **Reserved space gap** are not
  available. They move the Start button, which only code running inside Explorer
  can do.
- Taskbar Styler themes are not supported.
- While moving the widget, clicking elsewhere keeps the new place. The mod discards
  it.
- The **Place** and **Match the clock and tray icons** settings and the column for
  taskbars at the side are new.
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

# barometer

CPU, GPU, RAM and VRAM on the Windows 11 taskbar, with temperatures and history
graphs. A single small app, written in Rust.

> **Status:** early development. The widget, its settings and the tray icon work.
> Moving the widget by mouse, showing it on several monitors and an installer are
> still to come.

barometer is a standalone port of the Windhawk mod
[Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info).
It aims for the same widget and the same settings without needing Windhawk.

## Using it

Start `barometer.exe` and the widget appears on the taskbar, with an icon in the
notification area (Windows may first put it behind the `^` arrow). Click the icon
for settings. Right-click it for **Start with Windows** and **Exit**. Starting
`barometer.exe` a second time also opens the settings.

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

# barometer

CPU, GPU, RAM and VRAM on the Windows 11 taskbar, with temperatures and history
graphs. A single small app, written in Rust.

> **Status:** early development. The widget and its readings work. There is no
> settings window, tray icon or installer yet.

barometer is a standalone port of the Windhawk mod
[Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info).
It aims for the same widget and the same settings without needing Windhawk.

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

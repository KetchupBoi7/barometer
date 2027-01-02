<img src="docs/icon.png" width="72" alt="">

# barometer

What your PC is doing, on the Windows 11 taskbar: processor, graphics card,
memory, temperatures and, if you like, some forty other readings. One small
program, written in Rust.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/widget.png">
  <img src="docs/demo.png" width="600" alt="The widget on a taskbar: CPU and GPU use with temperatures and graphs, then RAM and VRAM with bars. It changes to rings and dials, and then to two colorful themes, one with a running cat.">
</picture>

It started as a port of the Windhawk mod
[Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info)
and still looks like it at first. From there you can change nearly everything:

![Rings, dials, graphs behind numbers, and four of the themes](docs/looks.png)

- **Show what you want:** any readings, in any order, as text, graphs, bars, rings
  or dials. Scroll over the widget to see more.
- **Ask for details:** rest the pointer on it, or click it for bigger graphs and the
  apps that use the most.
- **Get told:** a notification when something stays too hot, a disk is full, the
  battery runs low or the graphics card disappears.
- **Keep it running:** stop the PC from falling asleep for as long as you want, or turn
  all screens black while it goes on working.
- **Make it yours:** themes, colors, several widgets, settings for each monitor, and
  profiles for games, work or battery that switch by themselves.
- **No ads, no account, no tracking.** It goes online only for what you turn on.

English and Ukrainian.

## Installing

barometer is one file for 64-bit Windows 11. It needs no admin rights.

1. Download `barometer.exe` from the [latest release](../../releases/latest).
   (`barometer-arm64.exe` is for PCs with an ARM processor, such as a Snapdragon.)
2. Put it in a folder where it can stay, and start it. The widget appears on the
   taskbar, and a short welcome helps with the first choices.

That is all. If you would rather have it in the Start menu and among the installed
apps of Windows, choose **Install** on the **App** page of the settings. With
[Scoop](https://scoop.sh), this does the same as steps 1 and 2:

```
scoop install https://github.com/KetchupBoi7/barometer/releases/latest/download/barometer.json
```

The file isn't signed, because certificates for that cost money every year. So
Windows may warn you the first time: choose **More info**, then **Run anyway**. You
can [check that the file is the one GitHub built](docs/help.md#checking-the-download).

### Updating

**Check for updates** on the **Updates** page asks GitHub for a newer version and
shows what is new in it. You can install it at once or at the next start, be
reminded later, or skip it. barometer compares the download with the checksum that
GitHub lists and tries it out before it takes over. Settings are kept, and you can go
back to an older version on the same page.

With **Look for new versions** turned on, it asks once a day by itself.

### Removing

If you chose **Install**, remove barometer like any other app in the settings of
Windows. Otherwise turn off **Start with Windows**, choose **Exit** in its menu and
delete `barometer.exe`. Its settings are in `%APPDATA%\barometer`.

## Using it

| | |
|---|---|
| Rest the pointer on it | Details |
| Click | Bigger graphs, highs, lows and averages, and the busiest apps |
| Scroll | The next view: processor, graphics card, memory and disks, network |
| Middle button | Task Manager |
| Right-click | The menu |
| Drag an edge | Make it wider or narrower |

Each of these can do something else, or nothing. The icon beside the clock has the
same menu. Windows may first put it behind the `^` arrow.

<img src="docs/details.png" width="324" alt="Details with graphs of the last minutes and the apps that use the most">

Starting `barometer.exe` a second time opens the settings. Changes apply at once, and
Ctrl+Z takes them back.

![The settings, with a live preview of the widget at the top](docs/settings.png)

![The Appearance page with its themes](docs/appearance.png)

**[The guide](docs/help.md)** has the rest: what each reading needs, alerts, profiles,
sleep and screens, links to other programs, and what to try if something doesn't work.

### CPU temperature

On most PCs Windows doesn't tell apps how hot the processor is, so the widget shows
`--°C`. Rest the pointer on it and it says why. It finds the temperature by itself
while one of these programs runs: [HWiNFO](https://www.hwinfo.com) (with **Shared
Memory Support** turned on),
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
(with its web server), [Core Temp](https://www.alcpu.com/CoreTemp/),
[AIDA64](https://www.aida64.com) or
[MSI Afterburner](https://www.msi.com/Landing/afterburner). The temperature of the
graphics card needs nothing extra.

## Moving the widget

Choose **Move the widget** in the menu. Then drag it to any free place on any
taskbar, or use the keyboard:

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
notification area, it stays next to that when it moves. It can also leave the taskbar
and float above other windows.

![The Position page of the settings](docs/settings-position.png)

- **Several monitors:** the widget can be on one taskbar or on all of them, and each
  can have its own place and settings. If its monitor is unplugged, it waits on the
  main one and returns later.
- **No room:** it first shrinks, then uses a smaller layout. If nothing fits, it
  hides, and its icon and the settings say so.

  ![The four layouts: full with network speed, without graphs, compact in two rows, and compact in one row](docs/layouts.png)

- **Width:** any number of pixels, just as wide as what it shows, or as wide as the
  clock and tray icons, for a taskbar with centered apps.
- **Taskbar at the left or right:** the readings are stacked in a column.

  ![A narrow and a wide column of readings](docs/side.png)

## For scripts and other programs

```
barometer --get cpuUse                 one reading
barometer --json                       all of them
barometer --do toggle                  hide or show the widget
barometer --set preferredLayout=full   change a setting
barometer --list                       what can be read and done
barometer --help                       everything else
```

The **Links** page has addresses for OBS, Stream Deck, Home Assistant, Prometheus and
a page for your phone. All of that is off until you turn it on.

## What has been tested

On real hardware only on one laptop so far: Windows 11 26H2, Intel Core i9 and NVIDIA
GeForce RTX 50, with three monitors at 100% and 125%. Tests on GitHub's machines also
start it on other versions of Windows.

**Not tested with the real thing:** sensors of the programs above, OpenRGB and
Discord, graphics cards by AMD and Intel Arc, external graphics cards, HDR, touch,
Remote Desktop, and programs that replace the taskbar. Taskbars at the top and sides
were only tested with stand-ins. If you have one of these, please
[say how it went](../../issues/new?template=tested.yml).

## Building

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```
cargo build --release
```

The program is then in `target\release`. [CONTRIBUTING.md](CONTRIBUTING.md) explains
how the code is organized and tested.

## Differences from the mod

- **Reserve space before the Start button** and **Reserved space gap** are not
  available. They move the Start button, which only code running inside Explorer
  can do.
- Taskbar Styler themes are not supported.
- While moving the widget, clicking elsewhere keeps the new place. The mod discards
  it.
- The settings file uses the names of the mod's settings, so the values can be copied
  over. Everything that the mod doesn't have is new.

## Credits

- [Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info)
  by Yevhenii Starychenko (GPL-3.0): the original design, layout rules, settings
  and sensor logic that this project ports.
- Michael Maltsev ([m417z](https://github.com/m417z)) (GPL-3.0): the D3DKMT GPU
  temperature technique used by the original mod.

barometer is an independent project. It is not affiliated with Windhawk or the
authors above, nor with any other program or company named here.

## Licence

[GPL-3.0](LICENSE), the same licence as the original mod.

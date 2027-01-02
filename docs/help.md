# The guide to barometer

What each part needs, and what to try if something doesn't work.

- [A reading is missing](#a-reading-is-missing)
- [CPU temperature](#cpu-temperature)
- [Graphics cards](#graphics-cards)
- [The widget isn't there](#the-widget-isnt-there)
- [Your own layout and views](#your-own-layout-and-views)
- [Alerts](#alerts)
- [Sleep and screens](#sleep-and-screens)
- [Widgets, monitors and profiles](#widgets-monitors-and-profiles)
- [Phones, other PCs and other programs](#phones-other-pcs-and-other-programs)
- [Updates](#updates)
- [Checking the download](#checking-the-download)
- [What goes online](#what-goes-online)
- [Where everything is stored](#where-everything-is-stored)
- [Commands](#commands)
- [Known problems](#known-problems)
- [Tested PCs](#tested-pcs)
- [Reporting a problem](#reporting-a-problem)

## A reading is missing

Rest the pointer on the widget. Below every `--` it says why there is no number and
what helps. The **Sensors** page lists the same for everything that barometer can
read, under **All readings**.

Many readings work on every PC. These need something:

| Reading | Needs |
|---|---|
| Processor temperature | One of the programs [below](#cpu-temperature), on most PCs |
| Processor power use | A processor that reports it to Windows |
| Graphics card power, fan, hottest spot | A card whose driver reports them |
| Fan speed | HWiNFO, LibreHardwareMonitor, AIDA64 or MSI Afterburner |
| Frames per second | MSI Afterburner with its RivaTuner Statistics Server |
| SSD temperature | A drive that reports it to Windows |
| Wi-Fi strength | Permission: Windows Settings, **Privacy & security**, **Location**, and let desktop apps use it. Windows protects it because Wi-Fi networks give away where you are |
| Mouse, headset or controller battery | A Bluetooth device or controller that tells Windows its level |
| Ping | An address that you enter. It goes online |
| AI chip (NPU) use | An NPU that Windows shows in Task Manager |

## CPU temperature

Only a driver with full access to the PC can ask the processor how hot it is.
barometer doesn't bring one: such drivers have been used by malware, and some games
and virus scanners object to them. Instead it finds the temperature in programs that
have one, as long as they run:

| Program | What to turn on there |
|---|---|
| [HWiNFO](https://www.hwinfo.com) | Settings, **Shared Memory Support**. In the free version it turns itself off after 12 hours |
| [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) | Options, **Remote Web Server**, **Run** |
| [Core Temp](https://www.alcpu.com/CoreTemp/) | Nothing |
| [AIDA64](https://www.aida64.com) | Preferences, External Applications, **shared memory** |
| [MSI Afterburner](https://www.msi.com/Landing/afterburner) | Nothing |

Let the program start with Windows, and the temperature is always there. With
several of them, the **Sensors** page decides which one to ask, and can search for a
sensor by name.

## Graphics cards

With more than one card, **Automatic** takes the one with the most memory of its own.
The **Sensors** page says which one that is right now, and can fix another one. To see
two at once, add a second item to [your own layout](#your-own-layout-and-views) and
choose the other card there.

**It shows `Zz`.** The card sleeps. Laptops do that to save power, and only asking
for its temperature would wake it up, so barometer doesn't. The numbers are back as
soon as an app uses the card. **Wake a sleeping card** on the **Sensors** page reads
it anyway, for a shorter battery life.

**The card is missing.** Windows itself doesn't list it. Restart the PC and look for
it in Device Manager. Some laptops switch the card off in their own power saving
modes. There is an alert for it, which is on at first.

## The widget isn't there

Look for its icon beside the clock, perhaps behind the `^` arrow, and rest the pointer
on it. It says so if the widget is hidden or has no room. The **Position** page says
more.

- **No room:** choose a smaller layout, another taskbar, or close some apps. It returns
  by itself when there is room again.
- **Hidden:** by its hotkey, by a profile, while you are away or while the screen is
  shared. **Hide the widget** in the menu brings it back.
- **The taskbar can't be used:** some programs replace it, an update of Windows could
  change it, and an Explorer that runs as administrator keeps other programs out. Then
  the widget floats above it, unless you turn that off.
- **No icon either:** start `barometer.exe` again. If that doesn't help, see
  [Reporting a problem](#reporting-a-problem). `barometer --verbose` in a terminal
  says what happens.

If it crashes, it writes down what happened and starts again by itself. If that happens
within a minute after a start, it stays off.

## Your own layout and views

Choose **Your own** under **What to show**, then **Add an item**. Items can be dragged
in the preview. Each one can have a second reading beside it, its own color, its own
label, and one of these looks: text, a graph, both, a graph behind the number, a bar, a
ring or a dial. Besides readings there are buttons, and a cat that runs faster the more
the processor has to do.

**Views** are more lists of items. Scrolling over the widget switches between them.

**Any sensor of another program** is a reading too. The **Sensors** page lists all that
it finds.

**Text from your own script** shows the first line that a command writes, such as

```
powershell -NoProfile -File C:\Scripts\weather.ps1
```

It runs every 30 seconds, or as often as you say on the **Sensors** page, and may take
up to 20 seconds.

## Alerts

There are two kinds on the **Alerts** page. **Colors** change the numbers on the widget.
**Notifications** are a list of things to watch: how high, for how long, and what to do
then. That can be a notification, a sound, an app to open or another power mode.

**No notification came.**

- Windows hides them while **Do not disturb** is on. They are still in the
  notification center.
- barometer keeps quiet during games and in its own quiet hours, both on the same page,
  and while alerts are snoozed in the menu.
- Each alert waits for a while first, because short peaks are normal.
- It comes once, and again only after things were normal in between.

## Sleep and screens

**Keep the PC awake** stops Windows from putting the PC to sleep because nobody uses it.
It lasts until you turn it off, also after a restart if barometer starts with Windows.
The screens go dark as usual, unless you keep them on too. A profile can have it, so
that the PC stays awake only while a certain app is in front, for example.

What it can't prevent, because Windows leaves no say to programs:

- **Closing the lid, the power button, and choosing Sleep.** What the lid does is a
  setting of Windows: search for **lid** in the Start menu. A closed laptop needs room to
  cool.
- **An empty battery**, and restarts for updates.
- **Laptops with Modern Standby** on battery: they can sleep once their screens are off.
  Keep the screens on, or plug it in.

`powercfg /requests`, as administrator, lists everything that keeps the PC awake.

**Turn the screens black** covers all of them while everything goes on running, and
keeps the PC awake meanwhile. Input counts once the mouse and the keys have been left
alone for a moment, so that the click that started it doesn't end it. A mouse that
trembles by itself doesn't end it either.

With **Switch them off too**, the screens really go off. That saves power, but some of
them tell Windows that they are gone, and then windows move to another screen. On a
laptop with Modern Standby that runs on battery they only turn black.

## Widgets, monitors and profiles

The **Widgets and profiles** page has all three. Each of them starts with the settings
for everything and keeps only what you change. While you change one, **Settings for** at
the top of a page says which.

- **Widgets:** several on the same taskbar or on different ones.
- **Monitors:** another layout or place on each.
- **Profiles:** other settings during games, on battery, while an app is in front, at
  some hours, or when you choose it in the menu. If several fit, the first one in the
  list counts.

## Phones, other PCs and other programs

All of this is on the **Links** page and off at first. **Show the readings in a
browser** starts a small web page on your PC. Only this PC can open it, unless you also
turn on **Also for phones and other PCs**. Then it needs the key that is part of each
link. Anyone in your network who has the link can see the readings, but not change
anything. It isn't encrypted, so don't open it to the internet.

| For | How |
|---|---|
| Your phone | Open the address there. The home screen can hold it like an app |
| Another PC with barometer | There, add the item **A reading of another PC** and paste the link |
| OBS | A browser source with the address that ends in `/overlay`. Its background is see-through |
| Stream Deck, small USB screens | The address that ends in `/widget.png`: the widget as a picture |
| Home Assistant | A REST sensor with the address that ends in `/api/readings` |
| Prometheus, Grafana | The address that ends in `/metrics` |
| Lights | [OpenRGB](https://openrgb.org) with its SDK server running. They go from blue to red with the heat |
| Discord | Your own application from discord.com/developers. Its name is what others see |

In Home Assistant:

```yaml
sensor:
  - platform: rest
    name: PC processor
    resource: http://192.168.1.20:8790/api/readings?key=YOUR_KEY
    value_template: "{{ value_json.readings.cpuUse.number | round(1) }}"
    unit_of_measurement: "%"
```

## Updates

barometer looks for new versions only when you press **Check for updates**, or once a
day if you turn that on. Nothing is installed without you, unless you also turn on
**Install them at the next start**.

It takes the file from this project's releases, compares it with the checksum that
GitHub lists, starts it once to see that it is the right version, and then swaps the
two. If the new one doesn't start, the old one stays.

- **Go back:** the **Updates** page lists older versions. They ignore settings that they
  don't know, so save a copy of yours first, on the **App** page.
- **Without internet on this PC:** download the file on another one, then **Install from
  a file**.
- **In a protected folder** such as Program Files, Windows asks for permission first.
- **From Scoop, winget or Chocolatey:** these keep their own list of versions, so update
  it there. The page shows the command.

## Checking the download

Windows warns about programs without a signature that few people have used so far. To be
sure that yours is the one that GitHub built from this code, with
[GitHub's command line](https://cli.github.com):

```
gh attestation verify barometer.exe --repo KetchupBoi7/barometer
```

Or compare its checksum with the one in the notes of the release:

```
Get-FileHash barometer.exe
```

Building the same commit with the same tools gives the same file.
[CONTRIBUTING.md](../CONTRIBUTING.md#building-the-same-file) says how.

## What goes online

Nothing, unless you ask for it:

| What | Where to | At first |
|---|---|---|
| Checking for updates and downloading them | github.com | Only when you press the button |
| Ping | The address that you enter | Off |
| The web page | It waits for your own devices in the home network | Off |
| Readings of another PC | That PC in the home network | Off |
| OpenRGB, Discord, LibreHardwareMonitor | Programs on this PC. Discord then sends your status to its servers | Off, except that LibreHardwareMonitor is asked while it runs |
| Reporting a problem | GitHub's page for it opens in your browser with what you saw before | Only when you press the button |

## Where everything is stored

In `%APPDATA%\barometer`, or beside the program in a portable copy:

| File | |
|---|---|
| `config.toml` | All settings. It can be edited by hand, and changes apply at once |
| `config.positions.toml` | Where you dragged the widgets |
| `config.notes.toml` | What barometer remembers, such as skipped versions and the data used |
| `config.backups` | The settings of the last seven days on which they changed |
| `config.history` | Averages and highs of each minute, one file per day, for as long as the **History** page says |
| `config.log` | What happened. It never leaves the PC by itself |

A setting that can't be used falls back to its default, and barometer keeps a copy of
such a file before it saves over it. With a mistake that makes the whole file
unreadable, such as a missing quotation mark, a message names the line, and everything
goes on as before until it is right.

**Portable:** a file called `barometer.toml` next to the program is used instead of the
folder. **Portable copy** on the **App** page makes one.

## Commands

| Command | |
|---|---|
| `--settings [--page NAME]` | Show the settings |
| `--config FILE` | Use another settings file. Each file has a widget of its own |
| `--verbose` | Tell what happens in the terminal |
| `--readings [COUNT] [--all]` | Print readings once a second |
| `--json` | Print all readings once, for other programs |
| `--get READING` | Print one reading, such as `cpuUse` |
| `--do ACTION` | Let the running widget do something, such as `details` |
| `--list` | Print the names of all readings and actions |
| `--set KEY=VALUE` | Change a setting, such as `width=300` |
| `--export FILE`, `--import FILE` | Save all settings in a file, and load them again |
| `--allow-commands` | With `--import`: also load settings that start programs |
| `--install`, `--uninstall [--quiet]` | Add barometer to the installed apps, or remove it |
| `--report` | Print what a problem report says |
| `--version`, `--help` | |

## Known problems

- **Top and side taskbars, and programs that replace the taskbar** (StartAllBack,
  ExplorerPatcher, Start11) have only been tested with stand-ins. If the widget can't
  attach itself, it floats.
- **Games with anti-cheat** may object to windows above them. Only the floating widget is
  one. The one on the taskbar isn't.
- **Frames per second** come from RivaTuner, which draws into the game and has its own
  rules about anti-cheat.
- **The settings need OpenGL 2**, which some virtual machines and Remote Desktop
  connections don't have. The widget works without it, and the settings can be changed
  in `config.toml` or with `barometer --set`.
- **Remote Desktop:** Windows gives each connection its own graphics, so the readings of
  the graphics card can be missing there.
- **After a game in exclusive full screen** the widget can take a second to return.
- **Right-to-left languages:** the widget and its settings always run from left to right.

## Tested PCs

| Windows | Processor | Graphics | Monitors | Version |
|---|---|---|---|---|
| 11 Home 26H2, 64-bit | Intel Core i9-14900HX | NVIDIA GeForce RTX 5070 Laptop, Intel UHD | Three, 100% and 125%, one upright | 0.3.5 |

Every version is also tried on GitHub's machines: Windows 11 on ARM, Server 2025, and
Server 2022 with the taskbar of Windows 10. None of them has a graphics card.

Is yours missing? [Tell how it went](https://github.com/KetchupBoi7/barometer/issues/new?template=tested.yml),
also if everything works.

## Reporting a problem

**App**, **Report a problem** shows what the report will say: versions, hardware,
monitors, changed settings and the latest notes. Names, keys and addresses are left
out. Look it over, and **Copy and open GitHub** puts it on the clipboard and opens the
form. Nothing is sent by itself.

If the settings don't open, `barometer --report` prints the same.

# Starts barometer on the real desktop, uses it and checks what is there.
#
# Made for GitHub's machines, whose desktops nobody uses. On your own PC it shows
# a second widget and opens a few windows for about a minute. Your own settings stay
# as they are, and so does the rest of the PC without the switches below.
#
#   .\scripts\on-screen.ps1 -Program target\release\barometer.exe
param(
    [Parameter(Mandatory)] [string]$Program,
    # Where pictures of everything go.
    [string]$Pictures = 'pictures',
    # Also uses the real mouse and keyboard. Hands off meanwhile.
    [switch]$Mouse,
    # Also gives the screen this size, such as 1920x1080, until it is done.
    [string]$Size,
    # Also hides the taskbar for a moment and restarts Explorer, which closes folders.
    [switch]$Explorer,
    # Also installs and removes it, which replaces an installed copy.
    [switch]$Install
)
$ErrorActionPreference = 'Stop'
$Program = (Resolve-Path $Program).Path
New-Item -ItemType Directory -Force $Pictures | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class Screen {
    public struct Area { public int Left, Top, Right, Bottom; }
    public class Window {
        public IntPtr Handle;
        public string Class, Title, Parent;
        public bool Visible;
        public Area Area;
        // Filled in by whoever needs its middle.
        public int X, Y;
        public int Width { get { return Area.Right - Area.Left; } }
        public int Height { get { return Area.Bottom - Area.Top; } }
        public override string ToString() {
            var title = Title.Split('\n')[0].Trim();
            return Class + " '" + (title.Length > 60 ? title.Substring(0, 60) : title) + "' " + Width + "x" + Height + " at " + Area.Left + "," + Area.Top +
                (Parent == "" ? "" : " in " + Parent) + (Visible ? "" : ", hidden");
        }
    }
    delegate bool Each(IntPtr window, IntPtr unused);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr unused);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, Each each, IntPtr unused);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Area area);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint kind);
    [DllImport("user32.dll")] static extern IntPtr GetDesktopWindow();
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);

    static string Class(IntPtr window) { var text = new StringBuilder(256); GetClassNameW(window, text, 256); return text.ToString(); }

    public static void UsePixels() { SetProcessDpiAwarenessContext(new IntPtr(-4)); }
    public static void Close(IntPtr window) { PostMessageW(window, 0x10, IntPtr.Zero, IntPtr.Zero); }

    struct LastInput { public uint Size, Time; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LastInput last);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint what, int x, int y, int data, UIntPtr extra);
    [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint what, UIntPtr extra);
    public static double SecondsIdle() {
        var last = new LastInput { Size = 8 };
        GetLastInputInfo(ref last);
        return unchecked((uint)Environment.TickCount - last.Time) / 1000.0;
    }
    public static void Point(int x, int y) { SetCursorPos(x, y); mouse_event(1, 0, 0, 0, UIntPtr.Zero); }
    // 2 and 4 are the left button down and up, 8 and 16 the right one, and 2048 the wheel.
    public static void Button(uint what, int data) { mouse_event(what, 0, 0, data, UIntPtr.Zero); }
    public static void Key(byte key) { keybd_event(key, 0, 0, UIntPtr.Zero); keybd_event(key, 0, 2, UIntPtr.Zero); }

    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool GetWindowBand(IntPtr window, out uint band);
    // The process of the window in front.
    public static string FrontClass() { return Class(GetForegroundWindow()); }
    public static uint Front() { uint process; GetWindowThreadProcessId(GetForegroundWindow(), out process); return process; }
    // 1 is where ordinary windows are. Windows keeps programs off the others.
    public static uint TaskbarLevel() { uint band; GetWindowBand(FindWindowW("Shell_TrayWnd", null), out band); return band; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Mode {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Device;
        public ushort Version, Driver, Size, Extra;
        public uint Fields;
        public int X, Y;
        public uint Orientation, Output;
        public short Color, Duplex, Resolution, TrueType, Collate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Form;
        public ushort Pixels;
        public uint Bits, Width, Height, Flags, Frequency, Icm, Intent, Media, Dither, Reserved1, Reserved2, PanningWidth, PanningHeight;
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettingsW(ref Mode mode, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "ChangeDisplaySettingsW")] static extern int ResetDisplay(IntPtr none, uint flags);
    // Until the next start of Windows at most. Returns 0 if it worked.
    public static int Resize(uint width, uint height) {
        var mode = new Mode { Size = (ushort)Marshal.SizeOf(typeof(Mode)), Fields = 0x180000, Width = width, Height = height };
        return ChangeDisplaySettingsW(ref mode, 0);
    }
    public static void ResetSize() { ResetDisplay(IntPtr.Zero, 0); }
    // 0 is the width of the main screen and 1 its height, also after a change.
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int what);

    [StructLayout(LayoutKind.Sequential)]
    struct Bar { public uint Size; public IntPtr Window; public uint Message, Edge; public Area Area; public IntPtr State; }
    [DllImport("shell32.dll")] static extern IntPtr SHAppBarMessage(uint message, ref Bar bar);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowW(string name, string title);
    // Whether the taskbar hides by itself. Returns how it was.
    public static bool HideTaskbar(bool hide) {
        var bar = new Bar { Size = (uint)Marshal.SizeOf(typeof(Bar)), Window = FindWindowW("Shell_TrayWnd", null), State = new IntPtr(hide ? 1 : 0) };
        var before = SHAppBarMessage(4, ref bar).ToInt64() == 1;
        SHAppBarMessage(10, ref bar);
        return before;
    }
    // A window as it is now, or nothing if it is gone.
    public static Window About(IntPtr handle) {
        if (!IsWindow(handle)) return null;
        var title = new StringBuilder(512);
        GetWindowTextW(handle, title, 512);
        var window = new Window { Handle = handle, Class = Class(handle), Title = title.ToString(), Visible = IsWindowVisible(handle) };
        GetWindowRect(handle, out window.Area);
        var parent = GetAncestor(handle, 1);
        window.Parent = parent == IntPtr.Zero || parent == GetDesktopWindow() ? "" : Class(parent);
        return window;
    }
    // All windows of a process, also those inside windows of others.
    public static List<Window> Of(uint wanted) {
        var all = new List<Window>();
        Each one = (handle, unused) => {
            uint process;
            GetWindowThreadProcessId(handle, out process);
            var window = wanted == 0 || process == wanted ? About(handle) : null;
            if (window != null) all.Add(window);
            return true;
        };
        EnumWindows((handle, unused) => { one(handle, unused); EnumChildWindows(handle, one, IntPtr.Zero); return true; }, IntPtr.Zero);
        // While the Start menu is open, Windows lists neither the taskbar nor what is on it.
        if (TaskbarLevel() > 1) one(FindWindowW("Shell_TrayWnd", null), IntPtr.Zero);
        return all;
    }
}
'@
[Screen]::UsePixels()

$script:bad = 0
function Check([string]$what, [bool]$good, [string]$details = '') {
    if (-not $good) { $script:bad++ }
    Write-Host ("{0} {1}{2}" -f $(if ($good) { 'ok  ' } else { 'BAD ' }), $what, $(if ($details) { ": $details" }))
}
function Wait-For([scriptblock]$condition, [double]$seconds = 10) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        $found = & $condition
        if ($found) { return $found }
        Start-Sleep -Milliseconds 100
    } while ($clock.Elapsed.TotalSeconds -lt $seconds)
}
function Save-Picture([string]$name, $area, [int]$around = 0) {
    $left = $area.Left - $around; $top = $area.Top - $around
    $width = $area.Right + $around - $left; $height = $area.Bottom + $around - $top
    if ($width -lt 1 -or $height -lt 1) { return }
    try {
        $picture = New-Object Drawing.Bitmap $width, $height
        $graphics = [Drawing.Graphics]::FromImage($picture)
        $graphics.CopyFromScreen($left, $top, 0, 0, $picture.Size)
        $picture.Save((Join-Path $Pictures "$name.png"))
        $graphics.Dispose(); $picture.Dispose()
    } catch { Write-Host "     no picture of ${name}: $_" }
}
# Runs it as a command and returns what it says.
function Ask([string[]]$words) {
    $file = Join-Path $folder 'answer.txt'; $problem = Join-Path $folder 'problem.txt'
    $quoted = $words | ForEach-Object { if ($_ -match ' ') { "`"$_`"" } else { $_ } }
    $process = Start-Process $Program -ArgumentList $quoted -PassThru -WindowStyle Hidden -RedirectStandardOutput $file -RedirectStandardError $problem
    $null = $process.Handle
    if (-not $process.WaitForExit(30000)) { $process.Kill(); return 'TOO SLOW' }
    $script:code = $process.ExitCode
    if ($script:code) { Write-Host "     $words ended with $($script:code): $(Get-Content $problem -Encoding UTF8)" }
    (Get-Content $file -Raw -Encoding UTF8)
}

$folder = Join-Path ([IO.Path]::GetTempPath()) "barometer-on-screen-$PID"
New-Item -ItemType Directory -Force $folder | Out-Null
$config = Join-Path $folder 'config.toml'
$port = 8797
# A language of its own, because GitHub's machines have several.
Set-Content $config "language = `"english`"`nserver = true`nserverPort = $port`n" -Encoding ascii
$mine = '--config', $config

function Get-Screen { New-Object Drawing.Rectangle 0, 0, ([Screen]::GetSystemMetrics(0)), ([Screen]::GetSystemMetrics(1)) }
function Get-Taskbar { [Screen]::Of(0) | Where-Object Class -eq 'Shell_TrayWnd' | Select-Object -First 1 }
function Get-Front { (Get-Process -Id ([Screen]::Front()) -ErrorAction SilentlyContinue).ProcessName }
function Test-StartMenu { (Get-Front) -in 'StartMenuExperienceHost', 'SearchHost', 'SearchApp', 'ShellExperienceHost' }
# Windows opens it by itself when somebody signs in for the first time. In some
# versions the first Escape only leaves its search.
function Close-StartMenu {
    foreach ($try in 1..4) {
        if (-not $Mouse -or -not (Test-StartMenu)) { return }
        [Screen]::Key(0x1B); Start-Sleep -Milliseconds 700
    }
}
$version = (Ask '--version')
Check 'it knows its version' ($version -match '^barometer \d+\.\d+\.\d+') $version.Trim()
Write-Host "     in front: $(Get-Front), with the taskbar on level $([Screen]::TaskbarLevel())"
Close-StartMenu
$taskbar = Get-Taskbar
Check 'there is a taskbar' ($null -ne $taskbar) "$taskbar"
$screen = Get-Screen
Save-Picture 'screen' $screen

function Set-Setting([string]$setting) { [void](Ask ($mine + '--set', $setting)) }
function Get-Menu { Get-Mine '#32768' }
# What it shows, in the words for screen readers, without the numbers.
function Get-Words { (Get-Mine 'BarometerWidget').Title -replace '[-\d.,/%]+', '#' }
# The last place that it noted: the layout and its size.
function Get-Noted { Get-Content $errors | Where-Object { $_ -match "^\S+ placed '' at .*: (\w+), (\d+) x (\d+)" } | Select-Object -Last 1 }
# How often buttons on the taskbar came, went or moved.
function Get-Changes { @(Get-Content $errors | Where-Object { $_ -match '^\S+ taskbar changed' }).Count }
function Test-Inside($widget, $bar) {
    $widget -and $bar -and $widget.Area.Left -ge $bar.Area.Left -and $widget.Area.Right -le $bar.Area.Right -and
        $widget.Area.Top -ge $bar.Area.Top -and $widget.Area.Bottom -le $bar.Area.Bottom
}
function Move-To([int]$x, [int]$y) { [Screen]::Point($x, $y); Start-Sleep -Milliseconds 120 }
function Push([int]$down, [int]$up) { [Screen]::Button($down, 0); Start-Sleep -Milliseconds 60; [Screen]::Button($up, 0) }
function Drag([int]$x, [int]$y, [int]$by, [int]$down = 0, [int]$pause = 0) {
    Move-To $x $y
    [Screen]::Button(2, 0); Start-Sleep -Milliseconds 120
    foreach ($step in 1..4) { Move-To ($x + $by * $step / 4) ($y + $down * $step / 4) }
    Start-Sleep -Milliseconds $pause
    [Screen]::Button(4, 0); Start-Sleep -Milliseconds 600
}
# What only a real pointer shows. Nothing here waits for long.
function Use-Mouse {
    $middle = { Move-To ($screen.Width / 2) ($screen.Height / 3) }
    function Get-Place {
        $now = Wait-For { Get-Mine 'BarometerWidget' } 8
        if (-not $now) { throw 'The widget is gone.' }
        $now.X = ($now.Area.Left + $now.Area.Right) / 2; $now.Y = ($now.Area.Top + $now.Area.Bottom) / 2
        $now
    }

    if ([Screen]::SecondsIdle() -gt 65) {
        Set-Setting 'hideIdleMinutes=1'
        Check 'it hides while nobody is there' ($null -ne (Wait-For { if (-not (Get-Mine 'BarometerWidget')) { 'hidden' } } 8))
        [Screen]::Point(300, 300)
        Check 'and returns with the pointer' ($null -ne (Wait-For { Get-Mine 'BarometerWidget' } 8))
        Set-Setting 'hideIdleMinutes=0'
    }

    & $middle
    $at = Get-Place
    Move-To $at.X $at.Y; Move-To ($at.X + 3) $at.Y
    $panel = Wait-For { Get-Mine 'BarometerPanel' } 4
    Check 'resting the pointer shows details' ($null -ne $panel) "$panel"
    Start-Sleep -Milliseconds 500 # Until it has appeared.
    if ($panel) { Save-Picture 'hover' $panel.Area 6 }
    & $middle
    Check 'and leaving hides them' ($null -ne (Wait-For { if (-not (Get-Mine 'BarometerPanel')) { 'hidden' } } 4))

    Move-To $at.X $at.Y; Push 2 4
    Start-Sleep -Milliseconds 900
    $panel = Get-Mine 'BarometerPanel'
    Check 'a click shows bigger ones' ($panel.Height -gt 300) "$panel"
    Push 2 4
    Check 'and another click hides them' ($null -ne (Wait-For { if (-not (Get-Mine 'BarometerPanel')) { 'hidden' } } 4))
    & $middle

    $first = Get-Words
    Move-To $at.X $at.Y; [Screen]::Button(2048, -120)
    $next = Wait-For { $words = Get-Words; if ($words -ne $first) { $words } } 4
    Check 'the wheel shows the next view' ($null -ne $next) "$next"
    Start-Sleep -Milliseconds 700
    if ($taskbar) { Save-Picture 'view' $taskbar.Area }
    $noted = Get-Noted
    Check 'with more than one reading' ($noted -match 'Custom, (\d+) x' -and [int]$Matches[1] -ge 100) $noted
    [Screen]::Button(2048, 120)
    Check 'and turning it back shows the first one' ($null -ne (Wait-For { if ((Get-Words) -eq $first) { 'back' } } 4))

    # Nothing is left of such a small view where the pointer is, but it still counts.
    Set-Setting "views=[{name='Small',items=[{reading='cpuUse'}]}]"; Start-Sleep -Milliseconds 700
    foreach ($try in 1, 2) {
        $changes = Get-Changes
        Move-To ($at.Area.Right - 12) $at.Y; [Screen]::Button(2048, -120)
        $small = Wait-For { if ((Get-Words) -eq 'Processor use #') { Get-Noted } } 4
        if ($taskbar) { Start-Sleep -Milliseconds 400; Save-Picture 'view-small' $taskbar.Area }
        [Screen]::Button(2048, 120)
        $back = Wait-For { if ((Get-Words) -eq $first) { 'back' } } 4
        if ($back -or (Get-Changes) -eq $changes) { break }
        # Another program's button came or went, so the widget gave up the rest of its place.
        $now = Get-Place
        Move-To $now.X $now.Y; [Screen]::Button(2048, 120)
        [void](Wait-For { if ((Get-Words) -eq $first) { 'back' } } 4)
    }
    Check 'a view can be much smaller' ($null -ne $small) "$small"
    Check 'and the pointer needs no new aim' ($null -ne $back)

    Push 8 16
    $menu = Wait-For { Get-Menu } 4
    Check 'the right button opens the menu' ($null -ne $menu) "$menu"
    Start-Sleep -Milliseconds 300
    if ($menu) { Save-Picture 'menu' $menu.Area 6 }
    [Screen]::Key(0x1B); [Screen]::Key(0x1B)
    Check 'and Escape closes it' ($null -ne (Wait-For { if (-not (Get-Menu)) { 'closed' } } 4))
    & $middle

    # While Windows 11 shows its own menu, it tells others that nothing else is there.
    $tray = [Screen]::Of(0) | Where-Object { $_.Class -eq 'TrayNotifyWnd' -and $_.Visible } | Select-Object -First 1
    if ($tray) {
        Start-Sleep -Milliseconds 700
        $before = Get-Place
        Move-To ($tray.Area.Left - 3) $before.Y; Push 8 16; Start-Sleep -Milliseconds 2600
        $area = $taskbar.Area; $area.Top -= 200
        Save-Picture 'menu-of-windows' $area
        $now = Get-Mine 'BarometerWidget'
        Check "Windows' own menu doesn't move it" ($now.Area.Left -eq $before.Area.Left -and $now.Width -eq $before.Width) "$before, then $now"
        [Screen]::Key(0x1B); Start-Sleep -Milliseconds 300
        & $middle
    }

    # Small enough to have some room on every taskbar.
    Set-Setting 'width=80'
    [void](Wait-For { (Get-Mine 'BarometerWidget').Width -le 80 } 5)
    $before = Get-Place
    # Most people pause before they let go, and new readings arrive meanwhile.
    Drag ($before.Area.Right - 2) $before.Y 30 -pause 1500
    $after = Get-Mine 'BarometerWidget'
    Check 'dragging its edge makes it wider' ([Math]::Abs($after.Width - $before.Width - 30) -le 3) "$($before.Width), then $($after.Width) pixels"
    & $middle
    Start-Sleep -Milliseconds 1200
    $later = Get-Mine 'BarometerWidget'
    Check 'and it stays that wide' ($later.Width -eq $after.Width) "$($later.Width) pixels"

    [void](Ask ($mine + '--do', 'move'))
    $frame = Wait-For { [Screen]::Of($running.Id) | Where-Object { $_.Class -eq 'BarometerMover' -and $_.Visible -and [Math]::Abs($_.Width - $after.Width) -le 12 } | Select-Object -First 1 } 8
    Check 'it can be moved' ($null -ne $frame) "$frame"
    if ($frame) {
        if ($taskbar) { $area = $taskbar.Area; $area.Top -= 90; Save-Picture 'moving' $area }
        Drag (($frame.Area.Left + $frame.Area.Right) / 2) $before.Y 40
        [Screen]::Key(0x0D); Start-Sleep -Milliseconds 900
        $moved = Get-Mine 'BarometerWidget'
        Check 'and stays where it was dropped' ([Math]::Abs($moved.Area.Left - $after.Area.Left - 40) -le 8) "$($after.Area.Left), then $($moved.Area.Left)"
    }
    & $middle

    foreach ($look in 'card', 'blur') {
        Set-Setting "background=$look"; Start-Sleep -Milliseconds 700
        if ($taskbar) { Save-Picture "background-$look" $taskbar.Area }
    }
    Set-Setting 'floating=true'
    $floating = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now -and $now.Parent -eq '') { $now } } 5
    Check 'it can float' ($null -ne $floating) "$floating"
    if ($floating) {
        $at = Get-Place
        Drag $at.X $at.Y -150 -120
        $now = Get-Mine 'BarometerWidget'
        Check 'and be dragged anywhere' ([Math]::Abs($now.Area.Left - $at.Area.Left + 150) -le 3 -and [Math]::Abs($now.Area.Top - $at.Area.Top + 120) -le 3) "$at, then $now"
        & $middle
        Save-Picture 'floating' $now.Area 30
    }
    Set-Setting 'floating=false'; Set-Setting 'background=nothing'

    Set-Setting 'language=ukrainian'; Start-Sleep -Milliseconds 700
    $at = Get-Place
    Move-To $at.X $at.Y; Push 8 16
    $menu = Wait-For { Get-Menu } 4
    Start-Sleep -Milliseconds 300
    if ($menu) { Save-Picture 'menu-ukrainian' $menu.Area 6 }
    [Screen]::Key(0x1B); [Screen]::Key(0x1B); Start-Sleep -Milliseconds 300
    Push 2 4; Start-Sleep -Milliseconds 1200
    $panel = Get-Mine 'BarometerPanel'
    Check 'it speaks Ukrainian' ($panel.Title -match '[\u0400-\u04FF]') "$panel"
    if ($panel) { Save-Picture 'details-ukrainian' $panel.Area 6 }
    Push 2 4; & $middle
    Set-Setting 'language=english'
}
# Turns the screens black, and brings them back in each way there is.
function Use-BlackScreens {
    $ways = [ordered]@{
        'the mouse'      = { [Screen]::Point(500, 420) }
        'a key'          = { [Screen]::Key(0x10) }
        'a click'        = { Push 2 4 }
        'the same again' = { [void](Ask ($mine + '--do', 'blackScreens')) }
    }
    $sent = $false
    foreach ($way in $ways.Keys) {
        [Screen]::Point(300, 300)
        [void](Ask ($mine + '--do', 'blackScreens'))
        $black = Wait-For { Get-Mine 'BarometerBlack' } 5
        if (-not $sent) {
            $sent = $true
            Check 'the screen turns black' ($black -and $black.Width -ge $screen.Width -and $black.Height -ge $screen.Height) "$black"
            # One pixel is no movement.
            Start-Sleep -Milliseconds 1100
            [Screen]::Point(301, 300); Start-Sleep -Milliseconds 400
            Save-Picture 'black' $screen
            $picture = [Drawing.Bitmap]::FromFile((Join-Path $Pictures 'black.png'))
            $light = 0
            foreach ($x in 0..39) { foreach ($y in 0..39) {
                $pixel = $picture.GetPixel([int](($picture.Width - 1) * $x / 39), [int](($picture.Height - 1) * $y / 39))
                if ($pixel.R + $pixel.G + $pixel.B) { $light++ }
            } }
            $picture.Dispose()
            Check 'all of it, also the taskbar' ($light -eq 0) "$light of 1600 points aren't"
        } else { Start-Sleep -Milliseconds 1200 }
        $there = $null -ne (Get-Mine 'BarometerBlack')
        & $ways[$way]
        $gone = Wait-For { if (-not (Get-Mine 'BarometerBlack')) { 'gone' } } 4
        Check "$way brings it back" ($there -and $gone)
        Check 'and the taskbar doesn''t get the keys' ([Screen]::FrontClass() -notlike '*TrayWnd') "'$([Screen]::FrontClass())' is in front"
    }
    Close-StartMenu
}
# Windows lets no new window onto the taskbar while the Start menu is open.
function Use-StartMenu {
    Close-StartMenu
    $old = Get-Mine 'BarometerWidget'
    [Screen]::Key(0x5B)
    if (-not (Wait-For { Test-StartMenu } 6)) { Write-Host "     the Start menu doesn't open here"; return }
    Start-Sleep -Milliseconds 900 # Until it has appeared.
    Save-Picture 'start-menu' $screen
    $now = [Screen]::About($old.Handle)
    Check 'the widget stays when the Start menu opens' ($now.Visible -and $now.Parent -eq $old.Parent) "$now, with the taskbar on level $([Screen]::TaskbarLevel())"
    Set-Setting 'mouse=false' # This needs another window.
    $now = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now -and $now.Handle -ne $old.Handle) { $now } } 16
    Start-Sleep -Milliseconds 400
    Save-Picture 'start-menu-new' $screen
    Check 'and so does one that needs a new window then' ($null -ne $now) "$now"
    Close-StartMenu
    $now = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now.Parent -eq 'Shell_TrayWnd' -and -not (Test-StartMenu)) { $now } } 8
    Check 'which the taskbar takes as soon as it closes' (Test-Inside $now $taskbar) "$now"
    Set-Setting 'mouse=true'
}
# What an editor does: others find a changed file.
function Edit-File([string]$from, [string]$to) {
    $text = Get-Content $config -Raw
    if ($text -notmatch $from) { Write-Host "     '$from' isn't in the settings" }
    Set-Content $config ($text -replace $from, $to) -Encoding ascii -NoNewline
}

$errors = Join-Path $folder 'errors.txt'
$running = Start-Process $Program -ArgumentList ($mine + '--verbose') -PassThru -RedirectStandardError $errors
$null = $running.Handle
Write-Host "     started at $((Get-Date).ToUniversalTime().ToString('HH:mm:ss.ff'))"
function Get-Mine([string]$class) {
    [Screen]::Of($running.Id) | Where-Object { $_.Class -eq $class -and $_.Visible -and $_.Width -gt 1 } | Select-Object -First 1
}
try {
    $widget = Wait-For { Get-Mine 'BarometerWidget' } 20
    Check 'the widget is there' ($null -ne $widget) "$widget"
    if ($taskbar) {
        Check 'it is part of the taskbar' ($widget.Parent -eq 'Shell_TrayWnd') "parent '$($widget.Parent)'"
        Check 'it lies inside the taskbar' (Test-Inside $widget $taskbar) "$taskbar"
    }
    # The first readings need two looks at the counters.
    Start-Sleep -Seconds 4
    if ($taskbar) { Save-Picture 'taskbar' $taskbar.Area }

    $page = "http://127.0.0.1:$port"
    $answer = Wait-For { try { Invoke-RestMethod "$page/api/readings" -TimeoutSec 5 } catch { } } 10
    foreach ($name in 'cpuUse', 'ram') {
        $reading = $answer.readings.$name
        Check "it reads $name" ($reading.number -gt 0 -and $reading.number -le 100) "$($reading.text)"
    }
    Invoke-WebRequest "$page/widget.png?scale=3" -OutFile (Join-Path $Pictures 'widget.png') -UseBasicParsing
    Invoke-WebRequest "$page/widget.png?scale=3&theme=light" -OutFile (Join-Path $Pictures 'widget-light.png') -UseBasicParsing

    [void](Ask ($mine + '--do', 'details'))
    $panel = Wait-For { Get-Mine 'BarometerPanel' } 5
    Check 'the details open' ($null -ne $panel) "$panel"
    Start-Sleep -Seconds 2
    if ($panel) { Save-Picture 'details' (Get-Mine 'BarometerPanel').Area 6 }
    [void](Ask ($mine + '--do', 'details'))
    Check 'and close' ($null -ne (Wait-For { if (-not (Get-Mine 'BarometerPanel')) { 'closed' } } 5))

    [void](Ask ($mine + '--do', 'toggle'))
    Check 'the widget can be hidden' ($null -ne (Wait-For { if (-not (Get-Mine 'BarometerWidget')) { 'hidden' } } 5))
    [void](Ask ($mine + '--do', 'toggle'))
    Check 'and shown again' ($null -ne (Wait-For { Get-Mine 'BarometerWidget' } 5))

    if ($Size) {
        $width, $height = $Size -split 'x'
        Check "the screen can have $Size pixels" ([Screen]::Resize($width, $height) -eq 0)
        $fits = Wait-For { $script:taskbar = Get-Taskbar; $now = Get-Mine 'BarometerWidget'; if ($taskbar.Width -eq $width -and (Test-Inside $now $taskbar)) { $now } } 15
        Check 'it stays on the taskbar then' ($null -ne $fits) "$fits on $taskbar"
        $screen = Get-Screen
        Start-Sleep -Seconds 2
        Save-Picture 'taskbar-resized' $taskbar.Area
    }

    $before = (Get-Mine 'BarometerWidget').Width
    $less = [int]($before * 0.6)
    Set-Setting "width=$less"
    $narrow = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now -and $now.Width -le $less) { $now } } 5
    Check 'a change shows at once' ($null -ne $narrow) "$before, then $($narrow.Width) pixels"
    Edit-File '(?m)^width = \d+' 'width = 60'
    $edited = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now -and $now.Width -le 60) { $now } } 5
    Check 'and so does an edit of the file' ($null -ne $edited) "$($edited.Width) pixels"
    Edit-File '(?m)^width = \d+' 'width = "300'
    $told = Wait-For { Get-Content $errors | Where-Object { $_ -match '^\S+ settings: line \d+: ' } | Select-Object -Last 1 } 5
    Check 'a mistake there changes nothing' ($told -and (Get-Mine 'BarometerWidget').Width -eq $edited.Width) $told
    Edit-File '(?m)^width = .*' 'width = 300'
    Check 'until it is put right' ($null -ne (Wait-For { if ((Get-Mine 'BarometerWidget').Width -gt 60) { 'wider' } } 5))

    # The settings need OpenGL, which a machine without a graphics card may not have.
    $settings = Start-Process $Program -ArgumentList ($mine + '--settings', '--page', 'alerts') -PassThru
    $null = $settings.Handle
    $window = Wait-For {
        [Screen]::Of($settings.Id) | Where-Object { $_.Visible -and $_.Width -gt 150 -and $_.Class -in 'Window Class', '#32770' } | Select-Object -First 1
    } 20
    Check 'the settings open' ($null -ne $window) "$window"
    Start-Sleep -Seconds 3
    if ($window) {
        $window = [Screen]::Of($settings.Id) | Where-Object { $_.Handle -eq $window.Handle }
        Save-Picture 'settings' $window.Area
        [Screen]::Close($window.Handle)
        Check 'and close' ($settings.WaitForExit(8000))
    }
    if (-not $settings.HasExited) { $settings.Kill() }

    # Only administrators may ask Windows who keeps the PC awake.
    function Get-Waker { (powercfg /requests) -match 'barometer' }
    powercfg /requests | Out-Null
    if ($LASTEXITCODE -eq 0) {
        Set-Setting 'keepAwake=true'; Set-Setting 'keepScreensOn=true'
        Check 'it keeps the PC and the screen awake' ($null -ne (Wait-For { if (@(Get-Waker).Count -ge 2) { 'awake' } } 5)) "$(Get-Waker)"
        [void](Ask ($mine + '--do', 'awake'))
        Check 'until it is told to stop' ($null -ne (Wait-For { if (-not (Get-Waker)) { 'stopped' } } 5))
        Check 'and remembers that' ($null -ne (Wait-For { if ((Get-Content $config -Raw) -match '(?m)^keepAwake = false') { 'saved' } } 5))
    } else { Write-Host '     who keeps the PC awake only shows as administrator' }

    if ($Mouse) { Use-Mouse; Use-BlackScreens; Use-StartMenu }

    # Memory use is always above this, so it comes at once.
    Add-Content $config "`n[[rules]]`non = true`nreading = `"ram`"`nwhen = `"above`"`nvalue = 5`nseconds = 0`nnotify = true" -Encoding ascii
    $alert = Wait-For { Get-Content $errors | Where-Object { $_ -match '^\S+ alert: ' } | Select-Object -Last 1 } 8
    Check 'an alert tells somebody' ($null -ne $alert) $alert
    Start-Sleep -Seconds 1
    $area = New-Object Screen+Area
    $area.Left = $screen.Width - 460; $area.Right = $screen.Width; $area.Top = $screen.Height - 400; $area.Bottom = $screen.Height
    Save-Picture 'alert' $area

    if ($Explorer) {
        $hid = [Screen]::HideTaskbar($true)
        $away = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now.Area.Top -ge $screen.Height - 4) { $now } } 8
        Check 'it hides with the taskbar' ($null -ne $away) "$away, while '$([Screen]::FrontClass())' is in front"
        [void][Screen]::HideTaskbar($hid)
        $now = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now.Area.Bottom -le $screen.Height) { $now } } 8
        Check 'and comes back with it' ($null -ne $now) "$now"

        $old = (Get-Mine 'BarometerWidget').Handle
        Get-Process explorer | Stop-Process -Force
        # Windows starts it again by itself, usually at once.
        if (-not (Wait-For { Get-Process explorer -ErrorAction SilentlyContinue } 10)) { Start-Process explorer }
        $now = Wait-For { Close-StartMenu; $now = Get-Mine 'BarometerWidget'; if ($now -and $now.Handle -ne $old -and $now.Parent -eq 'Shell_TrayWnd') { $now } } 40
        Check 'it returns after Explorer restarts' ($null -ne $now) "$now"
        $taskbar = Get-Taskbar
        Start-Sleep -Seconds 4
        if ($taskbar) { Save-Picture 'taskbar-restarted' $taskbar.Area }
        Check 'to its place' (Test-Inside (Get-Mine 'BarometerWidget') $taskbar) "$(Get-Mine 'BarometerWidget')"
    }

    $report = Ask ($mine + '--report')
    Check 'the report says something' ($report -match 'Widget: ') ''
    Set-Content (Join-Path $Pictures 'report.txt') $report -Encoding UTF8
    Set-Content (Join-Path $Pictures 'readings.txt') (Ask ($mine + '--json')) -Encoding UTF8

    $running.Refresh()
    Write-Host ("     it uses {0:n1} MB and took {1:n2} s of processor time" -f ($running.PrivateMemorySize64 / 1MB), $running.TotalProcessorTime.TotalSeconds)
    $control = [Screen]::Of($running.Id) | Where-Object Class -eq 'BarometerControl' | Select-Object -First 1
    [Screen]::Close($control.Handle)
    Check 'it ends when asked' ($running.WaitForExit(8000)) "code $($running.ExitCode)"
    Check 'and leaves nothing on the taskbar' (-not ([Screen]::Of(0) | Where-Object Class -eq 'BarometerWidget'))
} finally {
    if (-not $running.HasExited) { $running.Kill() }
    if ($Size) { [Screen]::ResetSize() }
    Write-Host '--- what it said'
    Get-Content $errors | Where-Object { $_ -notmatch '^\S+ sample in ms' } | Select-Object -First 400 | Write-Host
    Write-Host '---'
}

if ($Install) {
    $home_ = Join-Path $env:LOCALAPPDATA 'Programs\barometer'
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'barometer.lnk'
    $entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\barometer'
    [void](Ask '--install', '--quiet')
    Check 'installing works' ($script:code -eq 0) "code $($script:code)"
    Check 'the program is where programs belong' (Test-Path (Join-Path $home_ 'barometer.exe'))
    Check 'it is in the Start menu' (Test-Path $shortcut)
    $listed = Get-ItemProperty $entry -ErrorAction SilentlyContinue
    Check 'Windows lists it' ($version -match [regex]::Escape("$($listed.DisplayVersion)") -and $listed.DisplayVersion) "$($listed.DisplayName) $($listed.DisplayVersion)"
    # Some people have their temporary files on another drive, where a running program can't go.
    $other = Get-PSDrive -PSProvider FileSystem | Where-Object { $_.Free -gt 1GB -and "$($_.Name):" -ne $env:SystemDrive } | Select-Object -First 1
    if ($other) {
        $env:TEMP = $env:TMP = Join-Path $other.Root 'barometer-temp'
        [void](New-Item -ItemType Directory -Force $env:TEMP)
    }
    $installed = Start-Process (Join-Path $home_ 'barometer.exe') -ArgumentList '--uninstall', '--quiet' -PassThru
    $null = $installed.Handle
    Check 'removing it works' ($installed.WaitForExit(20000) -and $installed.ExitCode -eq 0) "code $($installed.ExitCode), temporary files in $([IO.Path]::GetTempPath())"
    Check 'nothing is left' (-not (Test-Path $home_) -and -not (Test-Path $shortcut) -and -not (Test-Path $entry))
}
Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
if ($script:bad) { Write-Host "$($script:bad) bad"; exit 1 }
Write-Host 'All good.'

# Starts barometer on the real desktop, uses it and checks what is there.
#
# Made for GitHub's machines, whose desktops nobody uses. On your own PC it shows
# a second widget and opens a few windows for about a minute. Your own settings stay
# as they are, and so do the mouse and the keyboard without -Mouse.
#
#   .\scripts\on-screen.ps1 -Program target\release\barometer.exe
param(
    [Parameter(Mandatory)] [string]$Program,
    # Where pictures of everything go.
    [string]$Pictures = 'pictures',
    # Also uses the real mouse and keyboard. Hands off meanwhile.
    [switch]$Mouse,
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
    // All windows of a process, also those inside windows of others.
    public static List<Window> Of(uint wanted) {
        var all = new List<Window>();
        Each one = (handle, unused) => {
            uint process;
            GetWindowThreadProcessId(handle, out process);
            if (wanted == 0 || process == wanted) {
                var title = new StringBuilder(512);
                GetWindowTextW(handle, title, 512);
                var window = new Window { Handle = handle, Class = Class(handle), Title = title.ToString(), Visible = IsWindowVisible(handle) };
                GetWindowRect(handle, out window.Area);
                var parent = GetAncestor(handle, 1);
                window.Parent = parent == IntPtr.Zero || parent == GetDesktopWindow() ? "" : Class(parent);
                all.Add(window);
            }
            return true;
        };
        EnumWindows((handle, unused) => { one(handle, unused); EnumChildWindows(handle, one, IntPtr.Zero); return true; }, IntPtr.Zero);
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
    $file = Join-Path $folder 'answer.txt'
    $quoted = $words | ForEach-Object { if ($_ -match ' ') { "`"$_`"" } else { $_ } }
    $process = Start-Process $Program -ArgumentList $quoted -PassThru -WindowStyle Hidden -RedirectStandardOutput $file
    $null = $process.Handle
    if (-not $process.WaitForExit(30000)) { $process.Kill(); return 'TOO SLOW' }
    $script:code = $process.ExitCode
    (Get-Content $file -Raw -Encoding UTF8)
}

$folder = Join-Path ([IO.Path]::GetTempPath()) "barometer-on-screen-$PID"
New-Item -ItemType Directory -Force $folder | Out-Null
$config = Join-Path $folder 'config.toml'
$port = 8797
# A language of its own, because GitHub's machines have several.
Set-Content $config "language = `"english`"`nserver = true`nserverPort = $port`n" -Encoding ascii
$mine = '--config', $config

$version = (Ask '--version')
Check 'it knows its version' ($version -match '^barometer \d+\.\d+\.\d+') $version.Trim()
$taskbar = [Screen]::Of(0) | Where-Object Class -eq 'Shell_TrayWnd' | Select-Object -First 1
Check 'there is a taskbar' ($null -ne $taskbar) "$taskbar"

function Set-Setting([string]$setting) { [void](Ask ($mine + '--set', $setting)) }
function Get-Menu { Get-Mine '#32768' }
function Move-To([int]$x, [int]$y) { [Screen]::Point($x, $y); Start-Sleep -Milliseconds 120 }
function Push([int]$down, [int]$up) { [Screen]::Button($down, 0); Start-Sleep -Milliseconds 60; [Screen]::Button($up, 0) }
function Drag([int]$x, [int]$y, [int]$by, [int]$down = 0) {
    Move-To $x $y
    [Screen]::Button(2, 0); Start-Sleep -Milliseconds 120
    foreach ($step in 1..4) { Move-To ($x + $by * $step / 4) ($y + $down * $step / 4) }
    [Screen]::Button(4, 0); Start-Sleep -Milliseconds 600
}
# What only a real pointer shows. Nothing here waits for long.
function Use-Mouse {
    $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $middle = { Move-To ($screen.Width / 2) ($screen.Height / 3) }
    function Get-Place { $now = Get-Mine 'BarometerWidget'; $now.X = ($now.Area.Left + $now.Area.Right) / 2; $now.Y = ($now.Area.Top + $now.Area.Bottom) / 2; $now }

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

    $first = (Get-Mine 'BarometerWidget').Title -replace '[-\d.,/%]+', '#'
    Move-To $at.X $at.Y; [Screen]::Button(2048, -120)
    $next = Wait-For { $title = (Get-Mine 'BarometerWidget').Title -replace '[-\d.,/%]+', '#'; if ($title -ne $first) { $title } } 4
    Check 'the wheel shows the next view' ($null -ne $next) "$next"
    if ($taskbar) { Start-Sleep -Milliseconds 700; Save-Picture 'view' $taskbar.Area }
    [Screen]::Button(2048, 120); Start-Sleep -Milliseconds 400

    Push 8 16
    $menu = Wait-For { Get-Menu } 4
    Check 'the right button opens the menu' ($null -ne $menu) "$menu"
    Start-Sleep -Milliseconds 300
    if ($menu) { Save-Picture 'menu' $menu.Area 6 }
    [Screen]::Key(0x1B); [Screen]::Key(0x1B)
    Check 'and Escape closes it' ($null -ne (Wait-For { if (-not (Get-Menu)) { 'closed' } } 4))
    & $middle

    $before = Get-Place
    Drag ($before.Area.Right - 2) $before.Y 40
    $after = Get-Mine 'BarometerWidget'
    Check 'dragging its edge makes it wider' ([Math]::Abs($after.Width - $before.Width - 40) -le 3) "$($before.Width), then $($after.Width) pixels"
    & $middle

    [void](Ask ($mine + '--do', 'move'))
    $frame = Wait-For { [Screen]::Of($running.Id) | Where-Object { $_.Class -eq 'BarometerMover' -and $_.Visible -and [Math]::Abs($_.Width - $after.Width) -le 12 } | Select-Object -First 1 } 4
    Check 'it can be moved' ($null -ne $frame) "$frame"
    if ($frame) {
        if ($taskbar) { $area = $taskbar.Area; $area.Top -= 90; Save-Picture 'moving' $area }
        Drag (($frame.Area.Left + $frame.Area.Right) / 2) $before.Y 70
        [Screen]::Key(0x0D); Start-Sleep -Milliseconds 900
        $moved = Get-Mine 'BarometerWidget'
        Check 'and stays where it was dropped' ([Math]::Abs($moved.Area.Left - $after.Area.Left - 70) -le 12) "$($after.Area.Left), then $($moved.Area.Left)"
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

    # Memory use is always above this, so it comes at once.
    Add-Content $config "`n[[rules]]`non = true`nreading = `"ram`"`nwhen = `"above`"`nvalue = 5`nseconds = 0`nnotify = true" -Encoding ascii
    Start-Sleep -Seconds 4
    $area = New-Object Screen+Area
    $area.Left = $screen.Width - 460; $area.Right = $screen.Width; $area.Top = $screen.Height - 400; $area.Bottom = $screen.Height
    Save-Picture 'alert' $area
    Check 'an alert tells somebody' ([bool](Select-String $errors -Pattern '^alert: ' -Quiet))
}

$errors = Join-Path $folder 'errors.txt'
$running = Start-Process $Program -ArgumentList ($mine + '--verbose') -PassThru -RedirectStandardError $errors
$null = $running.Handle
function Get-Mine([string]$class) {
    [Screen]::Of($running.Id) | Where-Object { $_.Class -eq $class -and $_.Visible -and $_.Width -gt 1 } | Select-Object -First 1
}
try {
    $widget = Wait-For { Get-Mine 'BarometerWidget' } 20
    Check 'the widget is there' ($null -ne $widget) "$widget"
    if ($taskbar) {
        Check 'it is part of the taskbar' ($widget.Parent -eq 'Shell_TrayWnd') "parent '$($widget.Parent)'"
        $inside = $widget.Area.Left -ge $taskbar.Area.Left -and $widget.Area.Right -le $taskbar.Area.Right -and
            $widget.Area.Top -ge $taskbar.Area.Top -and $widget.Area.Bottom -le $taskbar.Area.Bottom
        Check 'it lies inside the taskbar' $inside "$taskbar"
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

    $before = (Get-Mine 'BarometerWidget').Width
    [void](Ask ($mine + '--set', 'width=300'))
    $narrow = Wait-For { $now = Get-Mine 'BarometerWidget'; if ($now -and $now.Width -lt $before) { $now } } 5
    Check 'a change shows at once' ($null -ne $narrow) "$before, then $($narrow.Width) pixels"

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

    if ($Mouse) { Use-Mouse }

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
    Write-Host '--- what it said'
    Get-Content $errors | Where-Object { $_ -notmatch '^sample in ms' } | Select-Object -First 80 | Write-Host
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
    $installed = Start-Process (Join-Path $home_ 'barometer.exe') -ArgumentList '--uninstall', '--quiet' -PassThru
    $null = $installed.Handle
    Check 'removing it works' ($installed.WaitForExit(20000) -and $installed.ExitCode -eq 0) "code $($installed.ExitCode)"
    Check 'nothing is left' (-not (Test-Path $home_) -and -not (Test-Path $shortcut) -and -not (Test-Path $entry))
}
Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
if ($script:bad) { Write-Host "$($script:bad) bad"; exit 1 }
Write-Host 'All good.'

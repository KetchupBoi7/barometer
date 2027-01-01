# Starts barometer on the real desktop, uses it and checks what is there.
#
# Made for GitHub's machines, whose desktops nobody uses. On your own PC it shows
# a second widget and opens a few windows for about a minute. It never touches the
# mouse, the keyboard or your own settings.
#
#   .\scripts\on-screen.ps1 -Program target\release\barometer.exe
param(
    [Parameter(Mandatory)] [string]$Program,
    # Where pictures of everything go.
    [string]$Pictures = 'pictures',
    # Also installs and removes it, which replaces an installed copy.
    [switch]$Install
)
$ErrorActionPreference = 'Stop'
$Program = (Resolve-Path $Program).Path
New-Item -ItemType Directory -Force $Pictures | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
Add-Type -AssemblyName System.Drawing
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
        public int Width { get { return Area.Right - Area.Left; } }
        public int Height { get { return Area.Bottom - Area.Top; } }
        public override string ToString() {
            return Class + " '" + Title + "' " + Width + "x" + Height + " at " + Area.Left + "," + Area.Top +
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
    Get-Content $errors | Select-Object -First 60 | Write-Host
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

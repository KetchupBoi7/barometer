# Finds where text is drawn on the taskbar, to compare two widgets.
# Reads screen pixels in the given strip only. Changes nothing.
#
#   .\measure-taskbar.ps1 -Left 0 -Width 430
param(
    [int]$Left = 0,
    [int]$Width = 430,
    [string]$Save,
    [int]$Zoom = 1,
    # A gap this wide separates two pieces of text.
    [int]$Gap = 5,
    [int]$Threshold = 40
)
Add-Type -AssemblyName System.Drawing
Add-Type -Namespace Native -Name Taskbar -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
public struct RECT { public int Left, Top, Right, Bottom; }
'@
[void][Native.Taskbar]::SetProcessDpiAwarenessContext([IntPtr]::new(-4))
$rect = New-Object Native.Taskbar+RECT
[void][Native.Taskbar]::GetWindowRect([Native.Taskbar]::FindWindowW('Shell_TrayWnd', $null), [ref]$rect)
$height = $rect.Bottom - $rect.Top
$bitmap = New-Object Drawing.Bitmap $Width, $height
$graphics = [Drawing.Graphics]::FromImage($bitmap)
$graphics.CopyFromScreen($rect.Left + $Left, $rect.Top, 0, 0, $bitmap.Size)
$graphics.Dispose()

if ($Save) {
    $large = New-Object Drawing.Bitmap ($Width * $Zoom), ($height * $Zoom)
    $graphics = [Drawing.Graphics]::FromImage($large)
    $graphics.InterpolationMode = 'NearestNeighbor'
    $graphics.PixelOffsetMode = 'Half'
    $graphics.DrawImage($bitmap, 0, 0, $large.Width, $large.Height)
    $large.Save($Save)
    $graphics.Dispose(); $large.Dispose()
}

# Text is grey, so how far each pixel is from the background is enough.
$back = $bitmap.GetPixel(2, 2)
$ink = New-Object 'int[,]' $Width, $height
for ($x = 0; $x -lt $Width; $x++) {
    for ($y = 0; $y -lt $height; $y++) {
        $p = $bitmap.GetPixel($x, $y)
        $ink[$x, $y] = [Math]::Max([Math]::Max([Math]::Abs($p.R - $back.R), [Math]::Abs($p.G - $back.G)), [Math]::Abs($p.B - $back.B))
    }
}
$bitmap.Dispose()
$middle = [int]($height / 2)
foreach ($row in @(@('top', 0, $middle), @('bottom', $middle, $height))) {
    $start = -1; $last = -1
    for ($x = 0; $x -le $Width; $x++) {
        $has = $false
        if ($x -lt $Width) {
            for ($y = $row[1]; $y -lt $row[2]; $y++) { if ($ink[$x, $y] -ge $Threshold) { $has = $true; break } }
        }
        if ($has) { if ($start -lt 0) { $start = $x }; $last = $x }
        if ($start -ge 0 -and ($x - $last -ge $Gap -or $x -eq $Width)) {
            $top = $height; $bottom = 0; $sum = 0; $weighted = 0.0; $down = 0.0
            for ($i = $start; $i -le $last; $i++) {
                for ($y = $row[1]; $y -lt $row[2]; $y++) {
                    $v = $ink[$i, $y]
                    if ($v -ge $Threshold) { $top = [Math]::Min($top, $y); $bottom = [Math]::Max($bottom, $y) }
                    $sum += $v; $weighted += $v * $i; $down += $v * $y
                }
            }
            # The centre of the ink moves with sub-pixel shifts; edges don't.
            '{0,-6} x {1,4}-{2,-4} y {3,2}-{4,-2} centre {5,7:n2},{6,5:n2}  ink {7}' -f $row[0], ($start + $Left), ($last + $Left), $top, $bottom, ($weighted / $sum + $Left), ($down / $sum), $sum
            $start = -1
        }
    }
}

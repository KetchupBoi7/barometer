# Writes the files that Scoop, winget and Chocolatey need for one version.
#
#   .\scripts\packages.ps1 -Version 0.3.0 -Files folder-with-both-programs -Out packages
#
# barometer.json goes to the release itself. Scoop can use it from there:
#   scoop install https://github.com/KetchupBoi7/barometer/releases/latest/download/barometer.json
# The winget folder is for a pull request to microsoft/winget-pkgs, and the
# Chocolatey folder for "choco pack" and "choco push". Both need accounts there.
# The workflow Packages tries all of this after a release.
param(
    [Parameter(Mandatory)] [string]$Version,
    [Parameter(Mandatory)] [string]$Files,
    [string]$Out = 'packages',
    [string]$Date = (Get-Date -Format 'yyyy-MM-dd')
)
$ErrorActionPreference = 'Stop'
$home_ = 'https://github.com/KetchupBoi7/barometer'
$download = "$home_/releases/download/v$Version"
$about = 'Processor, graphics card, memory, temperatures and more on the Windows 11 taskbar'
$long = 'barometer shows what the PC is doing on the taskbar: processor, graphics card, memory, temperatures and some forty other readings, as text, graphs, bars, rings or dials. It has alerts, themes, profiles and a history, needs no admin rights, and goes online only for what the user turns on.'
function Get-Hash([string]$file) { (Get-FileHash (Join-Path $Files $file) -Algorithm SHA256).Hash }
$x64 = Get-Hash 'barometer.exe'
$arm = Get-Hash 'barometer-arm64.exe'
# Without a mark at the start, which some of them don't understand.
function Write-Text([string]$path, [string]$text) {
    $path = Join-Path $Out $path
    New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
    $full = Join-Path (Resolve-Path (Split-Path $path)) (Split-Path $path -Leaf)
    [IO.File]::WriteAllText($full, $text.Replace("`r`n", "`n").Trim() + "`n")
}

Write-Text 'barometer.json' @"
{
    "version": "$Version",
    "description": "$about",
    "homepage": "$home_",
    "license": "GPL-3.0-only",
    "architecture": {
        "64bit": {
            "url": "$download/barometer.exe",
            "hash": "$($x64.ToLower())"
        },
        "arm64": {
            "url": "$download/barometer-arm64.exe#/barometer.exe",
            "hash": "$($arm.ToLower())"
        }
    },
    "bin": "barometer.exe",
    "shortcuts": [["barometer.exe", "barometer"]],
    "checkver": "github",
    "autoupdate": {
        "architecture": {
            "64bit": { "url": "$home_/releases/download/v`$version/barometer.exe" },
            "arm64": { "url": "$home_/releases/download/v`$version/barometer-arm64.exe#/barometer.exe" }
        }
    }
}
"@

$id = 'KetchupBoi7.barometer'
$schema = '1.12.0'
function Get-Start([string]$kind) {
    "# yaml-language-server: `$schema=https://aka.ms/winget-manifest.$kind.$schema.schema.json`n`nPackageIdentifier: $id`nPackageVersion: $Version"
}
Write-Text "winget/$id.yaml" @"
$(Get-Start 'version')
DefaultLocale: en-US
ManifestType: version
ManifestVersion: $schema
"@
Write-Text "winget/$id.installer.yaml" @"
$(Get-Start 'installer')
Platform:
- Windows.Desktop
MinimumOSVersion: 10.0.17763.0
InstallerType: portable
Commands:
- barometer
ReleaseDate: $Date
Installers:
- Architecture: x64
  InstallerUrl: $download/barometer.exe
  InstallerSha256: $x64
- Architecture: arm64
  InstallerUrl: $download/barometer-arm64.exe
  InstallerSha256: $arm
ManifestType: installer
ManifestVersion: $schema
"@
Write-Text "winget/$id.locale.en-US.yaml" @"
$(Get-Start 'defaultLocale')
PackageLocale: en-US
Publisher: KetchupBoi7
PublisherUrl: https://github.com/KetchupBoi7
PublisherSupportUrl: $home_/issues
PackageName: barometer
PackageUrl: $home_
License: GPL-3.0-only
LicenseUrl: $home_/blob/v$Version/LICENSE
ShortDescription: $about
Description: '$long'
Tags:
- cpu
- gpu
- hardware-monitor
- system-monitor
- taskbar
- temperature
- widget
ReleaseNotesUrl: $home_/releases/tag/v$Version
Documentations:
- DocumentLabel: Guide
  DocumentUrl: $home_/blob/main/docs/help.md
ManifestType: defaultLocale
ManifestVersion: $schema
"@

Write-Text 'chocolatey/barometer.nuspec' @"
<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://schemas.microsoft.com/packaging/2015/06/nuspec.xsd">
  <metadata>
    <id>barometer</id>
    <version>$Version</version>
    <title>barometer</title>
    <authors>KetchupBoi7</authors>
    <owners>KetchupBoi7</owners>
    <projectUrl>$home_</projectUrl>
    <packageSourceUrl>$home_/blob/main/scripts/packages.ps1</packageSourceUrl>
    <projectSourceUrl>$home_</projectSourceUrl>
    <docsUrl>$home_/blob/main/docs/help.md</docsUrl>
    <bugTrackerUrl>$home_/issues</bugTrackerUrl>
    <licenseUrl>$home_/blob/v$Version/LICENSE</licenseUrl>
    <iconUrl>https://cdn.jsdelivr.net/gh/KetchupBoi7/barometer@v$Version/docs/icon.png</iconUrl>
    <requireLicenseAcceptance>false</requireLicenseAcceptance>
    <releaseNotes>$home_/releases/tag/v$Version</releaseNotes>
    <tags>cpu gpu hardware-monitor system-monitor taskbar temperature widget</tags>
    <summary>$about</summary>
    <description>$long</description>
  </metadata>
  <files>
    <file src="tools\**" target="tools" />
  </files>
</package>
"@
Write-Text 'chocolatey/tools/chocolateyinstall.ps1' @"
`$ErrorActionPreference = 'Stop'
`$tools = Split-Path -Parent `$MyInvocation.MyCommand.Definition
`$program = Join-Path `$tools 'barometer.exe'
`$arm = `$env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or `$env:PROCESSOR_ARCHITEW6432 -eq 'ARM64'
Get-ChocolateyWebFile -PackageName 'barometer' -FileFullPath `$program ``
    -Url64bit `$(if (`$arm) { '$download/barometer-arm64.exe' } else { '$download/barometer.exe' }) ``
    -Checksum64 `$(if (`$arm) { '$arm' } else { '$x64' }) -ChecksumType64 'sha256'
# Its command doesn't wait for the widget to end.
Set-Content "`$program.gui" '' -Encoding Ascii
Install-ChocolateyShortcut -ShortcutFilePath (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'barometer.lnk') -TargetPath `$program
"@
Write-Text 'chocolatey/tools/chocolateyuninstall.ps1' @"
`$ErrorActionPreference = 'Stop'
Get-Process barometer -ErrorAction SilentlyContinue | Where-Object Path -like "`$(Split-Path -Parent `$MyInvocation.MyCommand.Definition)\*" | Stop-Process -Force
Remove-Item (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'barometer.lnk') -ErrorAction SilentlyContinue
"@
Get-ChildItem $Out -Recurse -File | ForEach-Object { Write-Host $_.FullName }

# Writes the notes of a release from CHANGELOG.md.
#
#   .\scripts\release-notes.ps1 -Version 0.3.0 -Files folder-with-both-programs
param(
    [Parameter(Mandatory)] [string]$Version,
    [Parameter(Mandatory)] [string]$Files,
    # Which code it was built from, and where that can be looked at.
    [string]$Commit = (git rev-parse HEAD),
    [string]$Run = ''
)
$ErrorActionPreference = 'Stop'
$home_ = 'https://github.com/KetchupBoi7/barometer'
$all = Get-Content (Join-Path $PSScriptRoot '..\CHANGELOG.md') -Raw -Encoding UTF8
$part = [regex]::Match($all, "(?ms)^## \[?$([regex]::Escape($Version))\]?[^\r\n]*\r?\n(.*?)(?=^## |\z)").Groups[1].Value.Trim()
if (-not $part) { throw "CHANGELOG.md says nothing about $Version." }
# GitHub keeps the line breaks of notes, unlike those of files.
$part = [regex]::Replace($part, '(?<=\S)\r?\n(?! *([-*+]|#|\d+\.) |\r?\n)\s*', ' ')
# One line of the table: the file, its checksum and the tools it was built with.
function Get-Line([string]$name) {
    $hash = (Get-FileHash (Join-Path $Files "$name.exe") -Algorithm SHA256).Hash.ToLower()
    $tools = Get-Content (Join-Path $Files "$name.txt") -ErrorAction SilentlyContinue
    "| ``$name.exe`` | ``$hash`` | $tools |"
}
$where = if ($Run) { " in [this run]($Run)" } else { '' }
@"
$part

<!-- more -->

## Installing

Download ``barometer.exe`` below, put it in a folder where it can stay, and start it. It is for 64-bit Windows 11 and needs no admin rights. ``barometer-arm64.exe`` is for PCs with an ARM processor, such as a Snapdragon.

The files aren't signed, so Windows may warn you the first time: choose **More info**, then **Run anyway**.

If you have barometer already, press **Check for updates** in its settings. Your settings are kept.

With [Scoop](https://scoop.sh): ``scoop install $home_/releases/latest/download/barometer.json``

## Checking the files

GitHub built both from commit $($Commit.Substring(0, 7))$where. ``gh attestation verify barometer.exe --repo KetchupBoi7/barometer`` [proves it]($home_/blob/main/docs/help.md#checking-the-download).

| File | SHA-256 | Built with |
|---|---|---|
$(Get-Line 'barometer')
$(Get-Line 'barometer-arm64')

barometer started as a port of the Windhawk mod [Taskbar System Info](https://github.com/starychenko/windhawk-taskbar-system-info) by Yevhenii Starychenko, under the same licence, GPL-3.0.
"@

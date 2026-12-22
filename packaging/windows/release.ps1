<#
.SYNOPSIS
Builds Sol's installer and its SHA256SUMS into dist\, and publishes them as a GitHub release.

.DESCRIPTION
Builds from the commit tagged v<version>, where <version> is Cargo.toml's, with no modified tracked files, so the installed Sol shows a clean version.
Needs Inno Setup 6 (winget install JRSoftware.InnoSetup) and, for -Publish, a gh that is logged in.

.PARAMETER Publish
Creates the GitHub release v<version> with the installer and SHA256SUMS.
The tag must already be pushed: the release is refused rather than tagging another commit.

.PARAMETER Snapshot
Builds from the current commit even when it isn't the release tag, to try the installer.
A snapshot can't be published.
#>
#Requires -Version 7.4
param(
    [switch]$Publish,
    [switch]$Snapshot
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

if ($Publish -and $Snapshot) {
    throw 'A snapshot build cannot be published.'
}

$root = Resolve-Path "$PSScriptRoot\..\.."
Push-Location $root
try {
    $version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages |
        Where-Object name -eq 'sol' |
        Select-Object -ExpandProperty version
    $tag = "v$version"

    if (-not $Snapshot) {
        if (git status --porcelain --untracked-files=no) {
            throw 'Tracked files have uncommitted changes; commit or stash them first.'
        }
        $at = git tag --points-at HEAD --list $tag
        if (-not $at) {
            throw "HEAD is not tagged $tag (Cargo.toml's version). Check out the release commit, or pass -Snapshot."
        }
    }

    $iscc = @(
        (Get-Command iscc -ErrorAction SilentlyContinue)?.Source
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    ) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    if (-not $iscc) {
        throw 'Inno Setup 6 not found. Install it with: winget install JRSoftware.InnoSetup'
    }

    # Makes this build the Sol that gets installed, rather than a development one.
    $env:SOL_PRODUCTION = '1'
    try {
        cargo build --release --locked
    }
    finally {
        Remove-Item Env:SOL_PRODUCTION
    }
    foreach ($exe in 'sol.exe', 'sol-url.exe') {
        $name = (Get-Item "$root\target\release\$exe").VersionInfo.ProductName
        if ($name -ne 'Sol') {
            throw "$exe is a development build ('$name'), not the Sol to install."
        }
    }

    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force $dist | Out-Null
    $setupName = "sol-$version-setup.exe"
    $setup = Join-Path $dist $setupName
    $sums = Join-Path $dist 'SHA256SUMS'
    Remove-Item $setup, $sums -ErrorAction SilentlyContinue

    & $iscc /Q "/DVersion=$version" "/DBinDir=$root\target\release" "/DOutputDir=$dist" `
        "$root\packaging\windows\sol.iss"

    # The format `sha256sum -c` reads; Sol's updater checks the installer against it.
    $hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText($sums, "$hash  $setupName`n")

    Write-Host "Built $setup"

    if ($Publish) {
        $notes = New-TemporaryFile
        try {
            git tag --list --format='%(contents:body)' $tag | Set-Content $notes
            gh release create $tag $setup $sums --verify-tag --title "Sol $version" --notes-file $notes
        }
        finally {
            Remove-Item $notes
        }
    }
}
finally {
    Pop-Location
}

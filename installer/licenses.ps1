# Collects the licenses of all crates in the app into the given file, for the installer.
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$root = Split-Path $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'

Push-Location $root
try {
    $all = (cargo metadata --format-version 1 --locked --filter-platform $target | Out-String | ConvertFrom-Json).packages
    # Only what ends up in the program, without build tools and tests.
    $used = cargo tree -p velosonic -e normal --locked --target $target --prefix none -f '{p}' |
        ForEach-Object { ($_ -split ' ')[0, 1] -join ' ' } | Sort-Object -Unique
} finally {
    Pop-Location
}

$texts = [ordered]@{}
$missing = @()
foreach ($package in $all | Sort-Object name, version) {
    $name = "$($package.name) v$($package.version)"
    if ($used -notcontains $name -or $package.name -like 'velosonic*') { continue }
    $title = "$($package.name) $($package.version) ($($package.license)) $($package.repository)"
    $files = @(Get-ChildItem (Split-Path $package.manifest_path) -File |
        Where-Object { $_.Name -match '^(licen[sc]e|copying|copyright|notice|unlicense)' })
    if (-not $files) {
        $missing += "$title - $($package.authors -join ', ')"
    }
    foreach ($file in $files) {
        $text = [IO.File]::ReadAllText($file.FullName).Replace("`r`n", "`n").Trim()
        # Most share the same words; those are printed once.
        if (-not $texts.Contains($text)) { $texts[$text] = @() }
        $texts[$text] += $title
    }
}
if ($texts.Count -eq 0) { throw 'no licenses found' }

$line = '=' * 78
$parts = @("VeloSonic contains the following libraries.")
if ($missing) {
    $parts += "$line`nWithout a license file of their own; the license is the one named here:`n`n" + ($missing -join "`n")
}
foreach ($entry in $texts.GetEnumerator()) {
    $parts += "$line`n" + ($entry.Value -join "`n") + "`n$('-' * 78)`n`n" + $entry.Key
}
[IO.File]::WriteAllText($Out, ($parts -join "`n`n").Replace("`n", "`r`n"), (New-Object Text.UTF8Encoding $true))
"$($texts.Count) license texts, $($missing.Count) crates without one"

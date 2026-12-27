# Builds the release and packs it into target\installer\VeloSonic-<version>.exe.
# Needs Inno Setup 6: winget install --id JRSoftware.InnoSetup -e --scope user
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

$compiler = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $compiler) { throw 'Inno Setup 6 not found' }

# The Radiant Lyrics key is compiled in from secrets.env; without it the feature is missing.
if (-not (Test-Path "$root\secrets.env")) { Write-Warning 'secrets.env is missing' }

$version = (Select-String -Path "$root\crates\app\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

# Its own build folder: a running development build does not lock it.
Push-Location $root
try {
    cargo build --release --target-dir target\setup
    if ($LASTEXITCODE) { throw 'cargo build failed' }
} finally {
    Pop-Location
}

& "$PSScriptRoot\licenses.ps1" -Out "$root\target\setup\THIRD-PARTY-LICENSES.txt"

$arguments = @("/DAppVersion=$version", '/Qp')
if ($Test) { $arguments += '/DTestSetup' }
& $compiler @arguments "$PSScriptRoot\velosonic.iss"
if ($LASTEXITCODE) { throw 'Inno Setup failed' }
Get-ChildItem "$root\target\installer\*.exe" | Format-Table Name, Length, LastWriteTime

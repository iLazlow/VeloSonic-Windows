# Packs the app for the Microsoft Store: target\store\VeloSonic-<version>.msix, not signed,
# as the Store does that. Needs the Windows SDK.
#   -Test uses an identity of its own, for trying the package on this PC:
#   Add-AppxPackage -Register target\store\app\AppxManifest.xml   (needs developer mode)
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot)
$release = "$root\target\setup\release"
$out = "$root\target\store"
$stage = "$out\app"

if ($Test) {
    $identity = [pscustomobject]@{
        name = 'VeloSonicStoreTest'; publisher = 'CN=VeloSonicStoreTest'
        publisherName = 'VeloSonic Test'; displayName = 'VeloSonic Store Test'
    }
} else {
    # From Partner Center, Product identity. None of it is secret.
    $file = "$PSScriptRoot\identity.json"
    if (-not (Test-Path $file)) { throw 'installer\store\identity.json is missing, see docs\ENTWICKLUNG.md' }
    $identity = [IO.File]::ReadAllText($file) | ConvertFrom-Json
}

$sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $sdk) { throw 'Windows SDK not found' }
$makeappx = $sdk.FullName
$makepri = "$($sdk.DirectoryName)\makepri.exe"

if (-not (Test-Path "$root\secrets.env")) { Write-Warning 'secrets.env is missing' }
$number = (Select-String -Path "$root\crates\app\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
# The Store wants a first number above 0 and a last one of 0: 0.22.0 is 1.22.0.0, 1.0.0 will be 2.0.0.0.
$v = [version]$number
$version = "$($v.Major + 1).$($v.Minor).$($v.Build).0"

Push-Location $root
try {
    cargo build --release --target-dir target\setup
    if ($LASTEXITCODE) { throw 'cargo build failed' }
} finally {
    Pop-Location
}

if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory "$stage\images" | Out-Null
Copy-Item "$PSScriptRoot\images\*.png" "$stage\images"
Copy-Item "$release\*.pri" $stage -Exclude 'resources.pri'
Copy-Item "$root\LICENSE" "$stage\LICENSE.txt"
& "$PSScriptRoot\..\licenses.ps1" -Out "$stage\THIRD-PARTY-LICENSES.txt"

$manifest = [IO.File]::ReadAllText("$PSScriptRoot\AppxManifest.xml")
foreach ($key in 'name', 'publisher', 'publisherName', 'displayName') {
    $manifest = $manifest.Replace("`$$key`$", [Security.SecurityElement]::Escape($identity.$key))
}
$manifest = $manifest.Replace('$version$', $version)
[IO.File]::WriteAllText("$stage\AppxManifest.xml", $manifest, (New-Object Text.UTF8Encoding $false))

# One index of the icons and of what WinUI brings; a packaged app looks nowhere else.
& $makepri createconfig /cf "$out\priconfig.xml" /dq en-US /pv 10.0.0 /o | Out-Null
if ($LASTEXITCODE) { throw 'makepri createconfig failed' }
$config = [xml](Get-Content "$out\priconfig.xml")
# Languages and scales stay in one package.
$split = $config.resources.SelectSingleNode('packaging')
if ($split) { [void]$config.resources.RemoveChild($split) }
$config.Save("$out\priconfig.xml")
& $makepri new /pr $stage /cf "$out\priconfig.xml" /mn "$stage\AppxManifest.xml" /of "$stage\resources.pri" /o | Out-Null
if ($LASTEXITCODE) { throw 'makepri new failed' }

# Now part of the index. The other files come after it, or it would list some of them twice.
Remove-Item "$stage\*.pri" -Exclude 'resources.pri'
Copy-Item "$release\velosonic.exe", "$release\*.dll" $stage
Copy-Item -Recurse "$release\Microsoft.UI.Xaml" $stage
foreach ($folder in Get-ChildItem $release -Directory | Where-Object { Test-Path "$($_.FullName)\*.mui" }) {
    New-Item -ItemType Directory "$stage\$($folder.Name)" | Out-Null
    Copy-Item "$($folder.FullName)\*.mui" "$stage\$($folder.Name)"
}

$package = "$out\VeloSonic$(if ($Test) { '-Test' })-$number.msix"
& $makeappx pack /d $stage /p $package /o | Select-Object -Last 2
if ($LASTEXITCODE) { throw 'makeappx failed' }
Get-Item $package | Format-Table Name, Length, LastWriteTime

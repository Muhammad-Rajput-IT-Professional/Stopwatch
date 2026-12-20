param(
    [ValidateSet('all', 'arm64', 'x64')]
    [string]$Architecture = 'all'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$env:PATH = "$env:USERPROFILE\.cargo\bin;${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer;$env:PATH"

function Assert-NativeSuccess([string]$Step) {
    if ($LASTEXITCODE -ne 0) { throw "$Step failed with exit code $LASTEXITCODE." }
}

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'Visual Studio C++ Build Tools and the Windows SDK are required.' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvarsall.bat'
$hostArchitecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
if ($hostArchitecture -notin @('Arm64', 'X64')) { throw 'Build on an ARM64 or x64 Windows host.' }
$hostVc = if ($hostArchitecture -eq 'Arm64') { 'arm64' } else { 'amd64' }
$hostTarget = if ($hostArchitecture -eq 'Arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }

cargo fmt --all -- --check
Assert-NativeSuccess 'Formatting'
& $env:ComSpec /c ('call "{0}" {1} >nul && cargo test --all-targets --target {2}' -f $vcvars, $hostVc, $hostTarget)
Assert-NativeSuccess 'Tests'
$metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
Assert-NativeSuccess 'Cargo metadata'
$version = $metadata.packages[0].version
$dist = Join-Path $root 'dist'
$intermediate = Join-Path $root 'target\installer'
New-Item -ItemType Directory -Force $dist, $intermediate | Out-Null

$wix = Join-Path $root '.tools\wix3'
$archive = Join-Path $root '.tools\wix314-binaries.zip'
if (-not (Test-Path (Join-Path $wix 'candle.exe'))) {
    New-Item -ItemType Directory -Force $wix | Out-Null
    Invoke-WebRequest 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip' -OutFile $archive
    if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne '6AC824E1642D6F7277D0ED7EA09411A508F6116BA6FAE0AA5F2C7DAA2FF43D31') {
        throw 'WiX archive checksum did not match the pinned official release.'
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $wix -Force
}

$architectures = if ($Architecture -eq 'all') { @('arm64', 'x64') } else { @($Architecture) }
foreach ($arch in $architectures) {
    $target = if ($arch -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
    $vc = if ($hostArchitecture -eq 'Arm64') {
        if ($arch -eq 'arm64') { 'arm64' } else { 'arm64_x64' }
    } else {
        if ($arch -eq 'arm64') { 'amd64_arm64' } else { 'amd64' }
    }
    & $env:ComSpec /c ('call "{0}" {1} >nul && cargo clippy --all-targets --target {2} -- -D warnings && cargo build --release --target {2}' -f $vcvars, $vc, $target)
    Assert-NativeSuccess "$arch Rust build"
    $exe = Join-Path $root "target\$target\release\stopwatch-rs.exe"
    $icon = Get-ChildItem (Join-Path $root "target\$target\release\build") -Recurse -Filter 'stop-watch.ico' |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
    if (-not $icon) { throw 'The Rust build did not generate the installer icon.' }
    $object = Join-Path $intermediate "$arch.wixobj"
    $installer = Join-Path $dist "StopWatch-$version-$arch.msi"
    & (Join-Path $wix 'candle.exe') -nologo -arch $arch "-dPlatform=$arch" "-dVersion=$version" "-dExePath=$exe" "-dIconPath=$icon" -out $object (Join-Path $PSScriptRoot 'StopWatch.wxs')
    Assert-NativeSuccess "$arch installer compilation"
    & (Join-Path $wix 'light.exe') -nologo -ext WixUIExtension -out $installer $object
    Assert-NativeSuccess "$arch installer linking"
    $windowsInstaller = New-Object -ComObject WindowsInstaller.Installer
    $database = $windowsInstaller.OpenDatabase($installer, 0)
    $summary = $database.SummaryInformation(0)
    if ($summary.Property(7) -ne "$arch;1033" -or ($summary.Property(15) -band 8) -ne 8) {
        throw "$arch MSI architecture or per-user privileges are incorrect."
    }
}

$checksums = Get-ChildItem $dist -Filter "StopWatch-$version-*.msi" | Sort-Object Name | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $_.Name
}
$checksums | Set-Content (Join-Path $dist 'SHA256SUMS.txt') -Encoding ascii
Get-ChildItem $dist -Filter '*.msi' | Select-Object Name, Length

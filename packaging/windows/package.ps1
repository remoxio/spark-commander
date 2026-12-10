# Builds the Windows release: a folder with the programs, 7-Zip and PDFium from
# vendor/ (fetched first), a zip of it and an installer, in target/release. libmpv,
# rclone and the Craft tools are add-ons (packaging/addons.sh). -Arch aarch64 cross-builds for ARM64 (needs MSVC's ARM64
# build tools and clang).
param([ValidateSet('x86_64', 'aarch64')] [string] $Arch = $(if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'aarch64' } else { 'x86_64' }))
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')
$platform = "windows-$Arch"
foreach ($file in "7zip\$platform\7z.exe", "pdfium\$platform\pdfium.dll") {
    if (-not (Test-Path "vendor\$file")) { throw "vendor\$file is missing: run vendor\$($file.Split('\')[0])\fetch.bat" }
}
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"$' | Select-Object -First 1).Matches.Groups[1].Value

$target = "$Arch-pc-windows-msvc"
cargo build --release --locked --target $target -p sc-gui -p sc-tui
if ($LASTEXITCODE) { throw 'cargo build failed' }
$bin = "target\$target\release"

# Each tool's folder, its license inside, beside the programs: where sc-core's bundled.rs looks.
$dir = "target\release\spark-commander-$version-$platform"
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item "$bin\sparkcommander.exe", "$bin\scmd.exe", LICENSE $dir
# scmd's viewer and editor alone, as mc's mcview and mcedit: scmd -v, scmd -e.
Set-Content -Encoding ascii "$dir\scview.cmd" '@"%~dp0scmd.exe" -v %*'
Set-Content -Encoding ascii "$dir\scedit.cmd" '@"%~dp0scmd.exe" -e %*'
foreach ($tool in '7zip', 'pdfium') {
    Copy-Item -Recurse "vendor\$tool\$platform" "$dir\$tool"
}

$zip = "$dir.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $dir -DestinationPath $zip
$dir
$zip

# The installer, Velopack's (vpk: dotnet tool install -g vpk): for the user alone, in
# %LocalAppData%\<packId>, with shortcuts on the desktop and in the Start menu. Not
# SparkCommander: %LocalAppData%\sparkcommander holds the app's data, which uninstalling would delete.
# While installing it shows splash.png, the app's icon with room under it for the progress bar.
$vpk = Get-Command vpk -ErrorAction SilentlyContinue
if (-not $vpk) { 'No installer: vpk is missing (dotnet tool install -g vpk).'; return }
$rid = if ($Arch -eq 'aarch64') { 'win-arm64' } else { 'win-x64' }
& $vpk.Source pack --packId Remoxio.SparkCommander --packVersion $version --packDir $dir --mainExe sparkcommander.exe `
    --icon packaging\windows\sparkcommander.ico --splashImage packaging\windows\splash.png --splashProgressColor '#0A78E0' `
    --packTitle 'Spark Commander' --packAuthors remoxio `
    --runtime $rid --channel $rid --outputDir target\velopack
if ($LASTEXITCODE) { throw 'vpk pack failed' }
$setup = "$dir-setup.exe"
Copy-Item "target\velopack\Remoxio.SparkCommander-$rid-Setup.exe" $setup
$setup

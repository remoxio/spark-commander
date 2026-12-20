# The Microsoft Store package: package.ps1's folder as an MSIX, then -Bundle puts
# both architectures' into one .msixbundle for Partner Center. Name, Publisher and
# PublisherDisplayName are Partner Center's (Product identity); the Store signs it.
param(
    [ValidateSet('x86_64', 'aarch64')] [string] $Arch = 'x86_64',
    [string] $Name = 'Remoxio.SparkCommander',
    [string] $Publisher = 'CN=remoxio',
    [string] $PublisherDisplayName = 'remoxio',
    [switch] $Bundle
)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"$' | Select-Object -First 1).Matches.Groups[1].Value
# The Store wants four parts, the last 0.
$store = "$version.0"
$sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" | Sort-Object FullName | Select-Object -Last 1
if (-not $sdk) { throw 'makeappx.exe is missing: install the Windows SDK' }
$tools = $sdk.DirectoryName

if ($Bundle) {
    $parts = "target\msix\bundle"
    if (Test-Path $parts) { Remove-Item -Recurse -Force $parts }
    New-Item -ItemType Directory $parts | Out-Null
    foreach ($arch in 'x86_64', 'aarch64') {
        $one = "target\release\spark-commander-$version-windows-$arch.msix"
        if (-not (Test-Path $one)) { throw "$one is missing: run msix.ps1 -Arch $arch first" }
        Copy-Item $one $parts
    }
    $out = "target\release\spark-commander-$version-windows.msixbundle"
    & "$tools\makeappx.exe" bundle /o /bv $store /d $parts /p $out | Out-Null
    if ($LASTEXITCODE) { throw 'makeappx bundle failed' }
    return $out
}

$platform = "windows-$Arch"
$dir = "target\release\spark-commander-$version-$platform"
if (-not (Test-Path "$dir\sparkcommander.exe")) { throw "$dir is missing: run package.ps1 -Arch $Arch first" }
$layout = "target\msix\$platform"
if (Test-Path $layout) { Remove-Item -Recurse -Force $layout }
Copy-Item -Recurse $dir $layout
# The package's aliases stand in for the .cmd files.
Remove-Item "$layout\scview.cmd", "$layout\scedit.cmd"
Copy-Item -Recurse packaging\windows\msix\Assets "$layout\Assets"

# Each translation, so the Store listing may be in its language: en first, Serbian in Cyrillic.
$tags = (Get-Content -Raw l10n\locales.json | ConvertFrom-Json).locales.tag | ForEach-Object {
    switch ($_) { 'en' { 'en-US' } 'sr' { 'sr-Cyrl' } default { $_ } }
}
$languages = ($tags | ForEach-Object { "    <Resource Language=`"$_`" />" }) -join "`r`n"
$manifest = (Get-Content -Raw packaging\windows\msix\AppxManifest.xml).
    Replace('{Name}', $Name).Replace('{Publisher}', $Publisher).Replace('{PublisherDisplayName}', $PublisherDisplayName).
    Replace('{Version}', $store).Replace('{Arch}', $(if ($Arch -eq 'aarch64') { 'arm64' } else { 'x64' })).Replace('{Languages}', $languages)
[IO.File]::WriteAllText((Resolve-Path $layout).Path + '\AppxManifest.xml', $manifest)

# resources.pri picks the icons' sizes (scale-200, targetsize-48…) for the manifest's plain names.
$config = "target\msix\priconfig-$platform.xml"
& "$tools\makepri.exe" createconfig /cf $config /dq en-US /pv 10.0.0 /o | Out-Null
if ($LASTEXITCODE) { throw 'makepri createconfig failed' }
& "$tools\makepri.exe" new /pr $layout /cf $config /mn "$layout\AppxManifest.xml" /of "$layout\resources.pri" /o | Out-Null
if ($LASTEXITCODE) { throw 'makepri new failed' }

$out = "$dir.msix"
& "$tools\makeappx.exe" pack /o /d $layout /p $out | Out-Null
if ($LASTEXITCODE) { throw 'makeappx pack failed' }
$out

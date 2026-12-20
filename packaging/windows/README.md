# The Windows release

`package.ps1` builds the release: a folder, a zip of it and an installer,
`spark-commander-<version>-windows-<arch>-setup.exe`, in `target/release`, for
x86_64, or ARM64 with `-Arch aarch64` (needs MSVC's ARM64 build tools and
clang). The installer is [Velopack](https://velopack.io)'s, made by its `vpk`
(`dotnet tool install -g vpk`, the version of the `velopack` crate in
`Cargo.lock`); without it, no installer:

```bat
vendor\7zip\fetch.bat && vendor\pdfium\fetch.bat
powershell -ExecutionPolicy Bypass -File packaging\windows\package.ps1
```

ARM64 on an x64 PC: Visual Studio's "MSVC ARM64 build tools" and LLVM
(`winget install LLVM.LLVM`); clang finds the C headers only in a developer
prompt for ARM64:

```bat
"%ProgramFiles(x86)%\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvarsall.bat" x64_arm64
set "PATH=%ProgramFiles%\LLVM\bin;%PATH%"
powershell -ExecutionPolicy Bypass -File packaging\windows\package.ps1 -Arch aarch64
```

| In the folder | From |
|---|---|
| `sparkcommander.exe` (the app), `scmd.exe` (in the terminal), `scview.cmd` and `scedit.cmd` (scmd's viewer and editor alone: `scmd -v`, `scmd -e`) | `cargo build --release`; the C runtime is linked in |
| `7zip\` | `vendor/7zip`, with its license |
| `pdfium\` | `vendor/pdfium`, with its licenses |

libmpv (video and sound), rclone (online storage) and the Craft tools (office
documents) are add-ons: the app works without them, and Settings > Add-ons
downloads them (`packaging/addons.sh`, in Git Bash, makes them).

## Installing

The installer needs no administrator: it puts the app in
`%LocalAppData%\Remoxio.SparkCommander` (not `SparkCommander`: the app's data is
in `%LocalAppData%\sparkcommander`, which uninstalling would delete), with shortcuts on the desktop and in the Start
menu, and Settings > Apps removes it. The app calls Velopack first thing
(`velopack::VelopackApp` in `main`), which answers the installer's calls: installed
or updated, it puts its folder (`…\current`) on the user's PATH, for `scmd`, `scview` and
`scedit` in any terminal; uninstalled, it takes it off. From the zip, Help > Terminal Version
does it.

Or unzip the zip anywhere and run `sparkcommander.exe`; nothing is installed.

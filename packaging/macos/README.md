# The macOS app

`bundle.sh` builds `Spark Commander.app` for Apple silicon or Intel, and a
zip and a disk image of it for a GitHub release, in
`target/<arch>-apple-darwin/release`: `spark-commander-<version>-macos-aarch64.dmg`
and `.zip`, and `…-macos-x86_64.dmg` and `.zip`. The disk image shows the app
beside a link to Applications, to drag it onto. An Apple silicon Mac builds both (Intel's needs
`rustup target add x86_64-apple-darwin`):

```sh
vendor/7zip/fetch.sh && vendor/pdfium/fetch.sh
packaging/macos/bundle.sh aarch64
packaging/macos/bundle.sh x86_64
```

| In the app | From |
|---|---|
| `Contents/MacOS/sparkcommander` | `cargo build --release -p sc-gui --target <arch>-apple-darwin` |
| `Contents/MacOS/7zz` | `vendor/7zip` |
| `Contents/Frameworks/libpdfium.dylib` | `vendor/pdfium` |
| `Contents/Resources/SparkCommander.icns` | the app's icon, beside this file |
| `Contents/Resources/licenses` | the licenses of all of them |

`cargo run -p sc-gui` runs the app through `run.sh` (cargo's runner in
`.cargo/config.toml`): from `target/<profile>/Spark Commander.app`, its
executable a hard link to the one built, so the Dock names it "Spark
Commander", not "sparkcommander".

It needs macOS 13 or later (PDFium's).

libmpv (video and sound), rclone (online storage) and the Craft tools (office
documents) are add-ons: the app works without them, and Settings > Add-ons
downloads the ones for its processor. `packaging/addons.sh` makes them, one
platform at a time; Intel's on Apple silicon:

```sh
vendor/rclone/build.sh macos-x86_64
PLATFORM=macos-x86_64 vendor/craft/build.sh
arch -x86_64 vendor/mpv/build.sh    # under Rosetta; needs brew install nasm
PLATFORM=macos-x86_64 packaging/addons.sh --upload
```

## Signing

Without `SIGN_IDENTITY` everything is signed ad hoc: the app runs, but a
copy downloaded from the internet is stopped by Gatekeeper until its user
lets it through (below). With an Apple Developer ID (Apple's Developer
Program), it is signed with that and the hardened runtime, ready to notarize:

```sh
SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" packaging/macos/bundle.sh
xcrun notarytool submit target/aarch64-apple-darwin/release/spark-commander-*-macos-aarch64.dmg --keychain-profile <profile> --wait
xcrun stapler staple target/aarch64-apple-darwin/release/spark-commander-*-macos-aarch64.dmg
```

Notarizing the disk image notarizes the app in it too, so the zip's copy
passes Gatekeeper online; staple the app as well and zip it again for that
copy to pass offline.

## Installing an app signed ad hoc

For a release's notes:

> Open the disk image (or unzip the zip) and drag **Spark Commander** to
> Applications. macOS stops apps that
> Apple has not checked: open it once, then go to **System Settings >
> Privacy & Security** and click **Open Anyway**. Or, in Terminal:
>
> ```sh
> xattr -dr com.apple.quarantine "/Applications/Spark Commander.app"
> ```

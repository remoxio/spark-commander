#!/bin/sh
# Builds "Spark Commander.app" for Apple silicon or Intel (`bundle.sh aarch64`
# or `bundle.sh x86_64`; this Mac's by default), with 7-Zip and PDFium from
# vendor/ (fetched first), and a disk image of it for a release, both in
# target/<arch>-apple-darwin/release. libmpv, rclone and the Craft tools are
# add-ons, apart from the app (packaging/addons.sh).
# SIGN_IDENTITY: a "Developer ID Application" certificate to sign with, for
# notarizing; unset, the app is signed ad hoc.
set -eu
cd "$(dirname "$0")/../.."
case "${1:-$(uname -m)}" in
    arm64 | aarch64) ARCH=aarch64 ;;
    x86_64) ARCH=x86_64 ;;
    *) echo "No macOS build for ${1:-$(uname -m)}: aarch64 or x86_64." >&2; exit 1 ;;
esac
PLATFORM=macos-$ARCH
TRIPLE=$ARCH-apple-darwin
OUT=target/$TRIPLE/release
for vendored in 7zip/$PLATFORM/7zz:fetch.sh pdfium/$PLATFORM/libpdfium.dylib:fetch.sh; do
    file=${vendored%:*}
    [ -e "vendor/$file" ] || { echo "vendor/$file is missing: run vendor/${file%%/*}/${vendored#*:}" >&2; exit 1; }
done
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)

cargo build --release --locked -p sc-gui -p sc-tui --target "$TRIPLE"

# Programs in MacOS, libraries in Frameworks (sc-core's bundled.rs looks there), the rest in Resources.
APP="$OUT/Spark Commander.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources/licenses/PDFium"
# scmd too: Help > Terminal Version links it into /usr/local/bin (as scview and scedit as well).
cp "$OUT/sparkcommander" "$OUT/scmd" "vendor/7zip/$PLATFORM/7zz" "$APP/Contents/MacOS/"
cp "vendor/pdfium/$PLATFORM/libpdfium.dylib" "$APP/Contents/Frameworks/"
LICENSES="$APP/Contents/Resources/licenses"
cp LICENSE "$LICENSES/Spark Commander.txt"
cp "vendor/7zip/$PLATFORM/License.txt" "$LICENSES/7-Zip.txt"
cp -R "vendor/pdfium/$PLATFORM/LICENSE" "vendor/pdfium/$PLATFORM/licenses" "$LICENSES/PDFium/"
cp packaging/macos/SparkCommander.icns "$APP/Contents/Resources/"

# macOS 13: PDFium's. Automatic graphics switching: mpv's OpenGL leaves a
# laptop on its integrated GPU.
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Spark Commander</string>
    <key>CFBundleExecutable</key>
    <string>sparkcommander</string>
    <key>CFBundleIconFile</key>
    <string>SparkCommander</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.airbusa.sparkcommander</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Spark Commander</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Folder</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>public.folder</string>
            </array>
        </dict>
    </array>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSDesktopFolderUsageDescription</key>
    <string>Spark Commander shows and works on the files you open.</string>
    <key>NSDocumentsFolderUsageDescription</key>
    <string>Spark Commander shows and works on the files you open.</string>
    <key>NSDownloadsFolderUsageDescription</key>
    <string>Spark Commander shows and works on the files you open.</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSLocalNetworkUsageDescription</key>
    <string>Spark Commander connects to the SFTP and FTP servers you open on your network.</string>
    <key>NSNetworkVolumesUsageDescription</key>
    <string>Spark Commander shows and works on the files you open.</string>
    <key>NSRemovableVolumesUsageDescription</key>
    <string>Spark Commander shows and works on the files you open.</string>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
</dict>
</plist>
EOF

# What is inside first, then the app around it.
SIGN=${SIGN_IDENTITY:--}
set -- --force --sign "$SIGN"
[ "$SIGN" = - ] || set -- "$@" --options runtime --timestamp
codesign "$@" "$APP"/Contents/Frameworks/*.dylib "$APP/Contents/MacOS/7zz" "$APP/Contents/MacOS/scmd"
codesign "$@" "$APP"
codesign --verify --strict "$APP"

# The disk image: the app beside a link to Applications, to drag it onto, and
# the app's icon as the disk's: .VolumeIcon.icns, with the custom-icon flag on
# the disk's top folder, set while the image is writable.
DMG="$OUT/spark-commander-$VERSION-macos-$ARCH.dmg"
STAGE="$OUT/dmg"
RW="$OUT/dmg-rw.dmg"
MOUNT="$OUT/dmg-mount"
rm -rf "$STAGE" "$DMG" "$RW"
mkdir "$STAGE" "$MOUNT"
ditto "$APP" "$STAGE/Spark Commander.app"
ln -s /Applications "$STAGE/Applications"
cp packaging/macos/SparkCommander.icns "$STAGE/.VolumeIcon.icns"
hdiutil create -quiet -volname "Spark Commander" -srcfolder "$STAGE" -fs HFS+ -format UDRW "$RW"
hdiutil attach -quiet -nobrowse -noautoopen -mountpoint "$MOUNT" "$RW"
xattr -wx com.apple.FinderInfo 0000000000000000040000000000000000000000000000000000000000000000 "$MOUNT"
hdiutil detach -quiet "$MOUNT"
hdiutil convert -quiet "$RW" -format ULMO -o "$DMG"
rm -rf "$STAGE" "$RW"
rmdir "$MOUNT"
[ "$SIGN" = - ] || codesign --sign "$SIGN" --timestamp "$DMG"
echo "$APP"
echo "$DMG"

#!/bin/sh
# Builds the Linux release for this computer's processor: a folder with the
# programs, 7-Zip, PDFium and rclone from vendor/ (fetched or built first),
# the menu entry and icons, and a tar.gz, a .deb and an .rpm of it, in
# target/release.
# BIN: a folder with sparkcommander and scmd (and the style helpers) already built
# (for another distribution, in its container); unset, they are built here.
set -eu
cd "$(dirname "$0")/../.."
# ARCH: another processor's, for programs built for it elsewhere (BIN).
ARCH=${ARCH:-$(uname -m)}
case "$ARCH" in
    x86_64 | aarch64) ;;
    *) echo "No Linux build for $ARCH." >&2; exit 1 ;;
esac
PLATFORM=linux-$ARCH
for vendored in 7zip/$PLATFORM/7zz:fetch.sh pdfium/$PLATFORM/libpdfium.so:fetch.sh rclone/$PLATFORM/rclone:build.sh; do
    file=${vendored%:*}
    [ -e "vendor/$file" ] || { echo "vendor/$file is missing: run vendor/${file%%/*}/${vendored#*:}" >&2; exit 1; }
done
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)

if [ -z "${BIN:-}" ]; then
    [ "$ARCH" = "$(uname -m)" ] || { echo "BIN: a folder with the programs built for $ARCH" >&2; exit 1; }
    cargo build --release --locked -p sc-gui -p sc-tui
    BIN=${CARGO_TARGET_DIR:-target}/release
fi

# Each tool's folder, its license inside, beside the programs: where sc-core's bundled.rs looks.
DIR=target/release/spark-commander-$VERSION-linux-$ARCH
rm -rf "$DIR"
mkdir -p "$DIR/share/applications" "$DIR/share/icons" "$DIR/share/metainfo"
cp "$BIN/sparkcommander" "$BIN/scmd" "$DIR/"
# scmd's viewer and editor alone, as mc's mcview and mcedit are mc by other names.
ln -s scmd "$DIR/scview"
ln -s scmd "$DIR/scedit"
# The desktop's look through its toolkit, KDE's Qt style, the GTK 3 theme
# of Xfce, MATE and Cinnamon, GNOME's libadwaita (desktop-look's helpers, from
# gpui-helper): built with the oldest Qt 6, GTK 3 and libadwaita the release is for.
for helper in desktop-look-qt:Qt6Widgets desktop-look-gtk:gtk+-3.0 desktop-look-adw:libadwaita-1; do
    name=${helper%%:*}
    if [ -e "$BIN/$name" ]; then
        cp "$BIN/$name" "$DIR/"
    elif [ "$ARCH" = "$(uname -m)" ] && pkg-config --exists "${helper#*:}"; then
        "$(packaging/linux/helpers.sh)/build.sh" "${name#desktop-look-}" "$DIR" >/dev/null
    else
        echo "No $name (no ${helper#*:} development files): the app draws those controls itself." >&2
    fi
done
for tool in 7zip pdfium rclone; do
    cp -R "vendor/$tool/$PLATFORM" "$DIR/$tool"
done
cp LICENSE "$DIR/"
cp packaging/linux/sparkcommander.desktop "$DIR/share/applications/"
cp -R packaging/linux/hicolor "$DIR/share/icons/"
# The software centre's page for the .deb and .rpm: icon, name, description.
cp packaging/linux/sparkcommander.metainfo.xml "$DIR/share/metainfo/io.github.remoxio.SparkCommander.metainfo.xml"

tar -czf "$DIR.tar.gz" -C target/release "$(basename "$DIR")"
echo "$DIR"
echo "$DIR.tar.gz"
packaging/linux/deb-rpm.sh "$DIR"

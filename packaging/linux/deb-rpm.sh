#!/bin/sh
# Makes a .deb and an .rpm of a release folder that package.sh built
# (spark-commander-<version>-linux-<arch>), beside it: the folder goes to
# /opt/spark-commander, its programs are linked from /usr/bin, the menu entry
# and icons go to /usr/share. Needs dpkg-deb for one and rpmbuild for the other.
set -eu
umask 022
DIR=$(cd "${1:?a release folder from package.sh}" && pwd)
NAME=$(basename "$DIR")
ARCH=${NAME##*-linux-}
VERSION=${NAME#spark-commander-}
VERSION=${VERSION%-linux-*}
case "$ARCH" in
    x86_64) DEB_ARCH=amd64 ;;
    aarch64) DEB_ARCH=arm64 ;;
    *) echo "$DIR is not a release folder from package.sh." >&2; exit 1 ;;
esac
OUT=$(dirname "$DIR")
SUMMARY="Twin-panel file manager"
ABOUT="A twin-panel file manager in the tradition of Total Commander, Krusader and
Midnight Commander, and scmd, the same file manager in a text terminal."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
ROOT=$WORK/root
mkdir -p "$ROOT/opt" "$ROOT/usr/bin"
cp -a "$DIR" "$ROOT/opt/spark-commander"
mv "$ROOT/opt/spark-commander/share" "$ROOT/usr/share"
for program in sparkcommander scmd scview scedit; do
    ln -s "/opt/spark-commander/$program" "$ROOT/usr/bin/$program"
done

# The libraries the programs link, and Vulkan, which GPUI draws with; the
# desktop-look helpers' Qt, GTK and libadwaita are used only where installed.
if command -v dpkg-deb >/dev/null; then
    mkdir "$ROOT/DEBIAN"
    cat > "$ROOT/DEBIAN/control" <<EOF
Package: spark-commander
Version: $VERSION
Architecture: $DEB_ARCH
Maintainer: remoxio <info@remoxio.app>
Installed-Size: $(du -sk --exclude=DEBIAN "$ROOT" | cut -f1)
Depends: libc6 (>= 2.31), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libvulkan1
Recommends: libwayland-client0, mesa-vulkan-drivers | vulkan-icd
Section: utils
Priority: optional
Homepage: https://github.com/remoxio/spark-commander
Description: $SUMMARY
$(echo "$ABOUT" | sed 's/^/ /')
EOF
    dpkg-deb --root-owner-group -Zxz --build "$ROOT" "$OUT/spark-commander_${VERSION}_$DEB_ARCH.deb" >/dev/null
    rm -r "$ROOT/DEBIAN"
    echo "$OUT/spark-commander_${VERSION}_$DEB_ARCH.deb"
else
    echo "No .deb: dpkg-deb is missing." >&2
fi

# rpm finds the linked libraries itself; nothing else is built, stripped or provided.
if command -v rpmbuild >/dev/null; then
    cat > "$WORK/spark-commander.spec" <<EOF
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
%global __requires_exclude_from ^/opt/spark-commander/desktop-look-
%global __provides_exclude_from ^/opt/spark-commander/
Name: spark-commander
Version: $VERSION
Release: 1
Summary: $SUMMARY
License: GPL-3.0-or-later
URL: https://github.com/remoxio/spark-commander
Requires: libvulkan.so.1()(64bit)
Recommends: libwayland-client.so.0()(64bit)

%description
$ABOUT

%install
mkdir -p %{buildroot}
cp -a "$ROOT"/. %{buildroot}/

%files
/opt/spark-commander
/usr/bin/sparkcommander
/usr/bin/scmd
/usr/bin/scview
/usr/bin/scedit
/usr/share/applications/sparkcommander.desktop
/usr/share/icons/hicolor/*/apps/sparkcommander.png
/usr/share/metainfo/io.github.remoxio.SparkCommander.metainfo.xml
EOF
    rpmbuild -bb --quiet --target "$ARCH" --define "_topdir $WORK/rpmbuild" --define "_rpmdir $OUT" \
        --define "_build_name_fmt %{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}.rpm" --define "_rpmformat 4" \
        "$WORK/spark-commander.spec"
    echo "$OUT/spark-commander-$VERSION-1.$ARCH.rpm"
else
    echo "No .rpm: rpmbuild is missing." >&2
fi

#!/bin/sh
set -eu
mkdir -p dist
root=$(mktemp -d)
mkdir -p "$root/DEBIAN" "$root/usr/bin"
install -Dm644 LICENSE "$root/usr/share/doc/homedrop/copyright"
install -m755 target/release/home-file-transfer "$root/usr/bin/homedrop"
mkdir -p "$root/usr/share/applications"
cat > "$root/usr/share/applications/homedrop.desktop" <<END
[Desktop Entry]
Type=Application
Name=HomeDrop
Exec=/usr/bin/homedrop --desktop
Terminal=false
Icon=folder-remote
Categories=Network;FileTransfer;
END
cat > "$root/DEBIAN/control" <<END
Package: homedrop
Version: 0.5.0
Architecture: amd64
Maintainer: HomeDrop <41122179+ssenoga@users.noreply.github.com>
Depends: libc6 (>= 2.35), libgcc-s1, libxkbcommon0, libgl1, libx11-6, libxcb1, xdg-utils
Description: Share files and text on a trusted private network
END
dpkg-deb --root-owner-group --build "$root" dist/HomeDrop-Linux-amd64.deb

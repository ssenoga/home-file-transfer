#!/bin/sh
set -eu
mkdir -p dist
root=$(mktemp -d)
mkdir -p "$root/DEBIAN" "$root/usr/bin"
install -m755 target/release/home-file-transfer "$root/usr/bin/homedrop"
cat > "$root/DEBIAN/control" <<END
Package: homedrop
Version: 0.2.0
Architecture: amd64
Maintainer: HomeDrop <41122179+ssenoga@users.noreply.github.com>
Depends: libc6 (>= 2.35), libgcc-s1
Description: Share files and text on a trusted private network
END
dpkg-deb --root-owner-group --build "$root" dist/HomeDrop-Linux-amd64.deb

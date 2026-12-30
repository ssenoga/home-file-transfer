#!/bin/sh
set -eu
mkdir -p dist
root=$(mktemp -d)
mkdir -p "$root/usr/local/bin" "$root/Applications"
lipo -create target/aarch64-apple-darwin/release/home-file-transfer target/x86_64-apple-darwin/release/home-file-transfer -output "$root/usr/local/bin/homedrop"
codesign --force --sign - "$root/usr/local/bin/homedrop"
printf '%s\n' '#!/bin/sh' 'exec /usr/local/bin/homedrop' > "$root/Applications/HomeDrop.command"
chmod 755 "$root/Applications/HomeDrop.command"
pkgbuild --root "$root" --identifier com.github.ssenoga.homedrop --version 0.2.0 --install-location / dist/HomeDrop-macOS-universal.pkg

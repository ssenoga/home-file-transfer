#!/bin/sh
set -eu
mkdir -p dist
root=$(mktemp -d)
mkdir -p "$root/usr/local/bin" "$root/Applications"
lipo -create target/aarch64-apple-darwin/release/home-file-transfer target/x86_64-apple-darwin/release/home-file-transfer -output "$root/usr/local/bin/homedrop"
codesign --force --sign - "$root/usr/local/bin/homedrop"
app="$root/Applications/HomeDrop.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp LICENSE "$app/Contents/Resources/LICENSE"
cp "$root/usr/local/bin/homedrop" "$app/Contents/MacOS/HomeDrop"
cat > "$app/Contents/Info.plist" <<'END'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.github.ssenoga.homedrop</string>
<key>CFBundleName</key><string>HomeDrop</string>
<key>CFBundleExecutable</key><string>HomeDrop</string>
<key>CFBundleVersion</key><string>0.5.0</string>
<key>CFBundleShortVersionString</key><string>0.5.0</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSLocalNetworkUsageDescription</key><string>Find and share HomeDrop inboxes on your private network.</string>
</dict></plist>
END
codesign --force --sign - "$app"
pkgbuild --root "$root" --identifier com.github.ssenoga.homedrop --version 0.5.0 --install-location / dist/HomeDrop-macOS-universal.pkg

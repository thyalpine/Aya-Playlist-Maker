#!/usr/bin/env bash
# Builds APM in release mode and packages it as a .deb for Ubuntu / Debian / Mint.
# Run it from anywhere:  ./build-deb.sh
set -euo pipefail

# ---- Edit this line: it is shown in the package details ----
MAINTAINER="alpine <uselessstuff@email.lol>"
# ------------------------------------------------------------

cd "$(dirname "$0")"

if [ ! -f assets/icon.png ]; then
  echo "assets/icon.png is missing. Run the icon step first." >&2
  exit 1
fi
if ! command -v convert >/dev/null 2>&1; then
  echo "ImageMagick is missing. Run: sudo apt install imagemagick" >&2
  exit 1
fi

NAME="apm"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
ARCH="$(dpkg --print-architecture)"
PKG="build/deb/${NAME}_${VERSION}_${ARCH}"
OUT="build/${NAME}_${VERSION}_${ARCH}.deb"

echo "== Building the release program (a few minutes the first time)"
cargo build --release --bin apm

echo "== Laying out the package"
rm -rf "$PKG"
install -D -m 0755 target/release/apm "$PKG/usr/bin/apm"

# Icons for the menu and taskbar
for size in 256 128 64 48 32; do
  dir="$PKG/usr/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$dir"
  convert assets/icon.png -resize "${size}x${size}" "$dir/apm.png"
done

# Menu entry
install -d "$PKG/usr/share/applications"
cat > "$PKG/usr/share/applications/apm.desktop" << 'EOF'
[Desktop Entry]
Type=Application
Name=Aya Playlist Maker
GenericName=Live playlist streamer
Comment=Create live M3U playlist streams from your videos
Exec=apm
Icon=apm
Terminal=false
Categories=AudioVideo;Video;
Keywords=playlist;stream;m3u;video;
StartupWMClass=apm
EOF
chmod 0644 "$PKG/usr/share/applications/apm.desktop"

# Licence / notices
install -d "$PKG/usr/share/doc/apm"
cat > "$PKG/usr/share/doc/apm/copyright" << 'EOF'
Aya Playlist Maker (APM)
Copyright (c) 2026 the APM author. All rights reserved.
(Replace this text once you have chosen a licence for APM.)

APM uses FFmpeg (https://ffmpeg.org), which is installed as a separate package
and is licensed under the LGPL or GPL depending on its build.
EOF
chmod 0644 "$PKG/usr/share/doc/apm/copyright"

# Package details
INSTALLED_SIZE="$(du -sk "$PKG" | cut -f1)"
install -d "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" << EOF
Package: ${NAME}
Version: ${VERSION}
Section: video
Priority: optional
Architecture: ${ARCH}
Depends: ffmpeg, libc6, libgl1, libxkbcommon0
Recommends: xdg-desktop-portal, vlc
Maintainer: ${MAINTAINER}
Installed-Size: ${INSTALLED_SIZE}
Description: Aya Playlist Maker - live M3U playlist streams
 APM lets you build a playlist of videos, trim them, add a watermark,
 and stream it live on your own computer as an M3U stream that you can
 open in VLC or any other player. Light on memory and easy to use.
EOF

echo "== Making the .deb"
mkdir -p build
dpkg-deb --build --root-owner-group "$PKG" "$OUT"

echo
echo "Done:"
ls -lh "$OUT"
echo
echo "Install it with:   sudo apt install ./$OUT"
echo "Remove it with:    sudo apt remove apm"

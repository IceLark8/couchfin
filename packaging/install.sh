#!/bin/sh
# Installs Couchfin for the current user. Run again to update.
set -e
from=$(cd "$(dirname "$0")" && pwd)
to="${XDG_DATA_HOME:-$HOME/.local/share}/couchfin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$to" "$apps"
if [ "$from" != "$to" ]; then
    rm -rf "$to/lib"
    cp -r "$from/couchfin" "$from/lib" "$from/icon.png" "$from/README.txt" "$to/"
fi
cat > "$apps/couchfin.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Couchfin
Comment=Jellyfin for a controller and a sofa
Exec="$to/couchfin"
Icon=$to/icon.png
Categories=AudioVideo;Video;Player;
EOF
echo "Installed. Start Couchfin from your applications, or add it to Steam as a non-Steam game."

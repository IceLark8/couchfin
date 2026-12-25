#!/bin/sh
# Installs Couchfin for the current user. Run again to update.
set -e
from=$(cd "$(dirname "$0")" && pwd -P)
to="${XDG_DATA_HOME:-$HOME/.local/share}/couchfin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
case "$to" in
    *[\"\`\$\\%]*|*"
"*) echo "The folder name $to has characters that menu entries can't hold." >&2; exit 1;;
esac
mkdir -p "$to" "$apps"
to=$(cd "$to" && pwd -P)
if [ "$from" != "$to" ]; then
    # Removed first, so that a running copy keeps its own files.
    rm -rf "$to/lib" "$to/licenses" "$to/couchfin"
    cp -r "$from/couchfin" "$from/lib" "$from/icon.png" "$from/README.txt" "$from/LICENSE.txt" "$from/licenses" "$to/"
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

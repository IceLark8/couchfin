#!/bin/bash
# check-release.sh SIGNED PACKAGES: is this release what the key holder signed?
# SIGNED holds update.json and update.json.sig, PACKAGES the three packages.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd) signed=$1 dir=$2
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT

# The app's own key, as the DER form that openssl reads.
key=$(sed -n 's/^const PUBLIC_KEY: &str = "\([0-9a-f]\{64\}\)";$/\1/p' "$here/../src/update.rs")
[ ${#key} = 64 ]
printf '%b' "$(sed 's/../\\x&/g' <<< "302a300506032b6570032100$key")" > "$tmp/key.der"
openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey "$tmp/key.der" \
    -in "$signed/update.json" -sigfile "$signed/update.json.sig"

v=$(jq -r .version "$signed/update.json")
for os in linux windows; do
    name=$(jq -r ".files[\"$os-x86_64\"].name" "$signed/update.json")
    [ "$name" = "couchfin-$v-$os-x86_64.tar.gz" ]
    echo "$(jq -r ".files[\"$os-x86_64\"].sha256" "$signed/update.json")  $dir/$name" | sha256sum -c
done
# The zip is not in the signed list, so it must hold the same files as the
# Windows package that is.
mkdir "$tmp/tar" "$tmp/zip"
tar xzf "$dir/couchfin-$v-windows-x86_64.tar.gz" -C "$tmp/tar"
unzip -q "$dir/couchfin-$v-windows-x86_64.zip" -d "$tmp/zip"
diff -r "$tmp/tar" "$tmp/zip"
[ "$(ls "$dir" | wc -l)" = 3 ]
echo "couchfin $v is what was signed"

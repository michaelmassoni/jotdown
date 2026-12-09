#!/bin/sh
# Set Jotdown's version everywhere it's written, and record the release.
#   sh build-aux/bump-version.sh 0.7.0
# Updates Cargo.toml (workspace version), Cargo.lock (jotdown, jotdown-core),
# flake.nix, ffi/ and android/app/build.gradle.kts, and adds <release version=... date=today/> to the top of the
# metainfo release list. Run from the repo root. Tag the merge vX.Y.Z.
set -eu
v=${1:?usage: bump-version.sh X.Y.Z}
echo "$v" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "not X.Y.Z: $v" >&2; exit 1; }
meta=linux/data/io.github.michaelmassoni.Jotdown.metainfo.xml
if grep -q "<release version=\"$v\"" "$meta"; then
  echo "$v is already in $meta" >&2
  exit 1
fi

sed -i "/^\[workspace.package\]/,/^\[/ s/^version = \".*\"/version = \"$v\"/" Cargo.toml
awk -v v="$v" '
  /^name = "jotdown(-core)?"$/ { print; getline; print "version = \"" v "\""; next }
  { print }
' Cargo.lock > Cargo.lock.new && mv Cargo.lock.new Cargo.lock
sed -i "s/^\(        version = \)\"[^\"]*\";/\1\"$v\";/" flake.nix
sed -i "s|^\( *\)<releases>\$|&\n\1  <release version=\"$v\" date=\"$(date +%Y-%m-%d)\"/>|" "$meta"

grep -n "^version" Cargo.toml
grep -n -A1 '^name = "jotdown' Cargo.lock | grep version
grep -n 'version = "' flake.nix
grep -n -m1 '<release ' "$meta"

# Android: the ffi crate (own workspace) and the app's versionName.
sed -i "0,/^version = \".*\"/ s//version = \"$v\"/" ffi/Cargo.toml
awk -v v="$v" '
  /^name = "jotdown-(core|ffi)"$/ { print; getline; print "version = \"" v "\""; next }
  { print }
' ffi/Cargo.lock > ffi/Cargo.lock.new && mv ffi/Cargo.lock.new ffi/Cargo.lock
sed -i "s/^val appVersion = \".*\"/val appVersion = \"$v\"/" android/app/build.gradle.kts
grep -n -m1 '^version' ffi/Cargo.toml
grep -n '^val appVersion' android/app/build.gradle.kts

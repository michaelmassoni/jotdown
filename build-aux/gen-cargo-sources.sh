#!/bin/sh
# Generate build-aux/cargo-sources.json (crates.io sources for the offline
# Flatpak build) from Cargo.lock. Run from the repo root after Cargo.lock
# changes:  sh build-aux/gen-cargo-sources.sh
# Only crates.io dependencies are supported (no git sources).
set -eu
if grep -q 'source = "git+' Cargo.lock; then
    echo "git dependencies are not supported" >&2
    exit 1
fi
awk '
function flush() {
    if (name != "" && src ~ /crates\.io-index/ && sum != "") {
        dir = name "-" ver
        printf "%s  {\n", (n++ ? ",\n" : "")
        printf "    \"type\": \"archive\",\n    \"archive-type\": \"tar-gzip\",\n"
        printf "    \"url\": \"https://static.crates.io/crates/%s/%s.crate\",\n", name, dir
        printf "    \"sha256\": \"%s\",\n    \"dest\": \"cargo/vendor/%s\"\n  },\n", sum, dir
        printf "  {\n    \"type\": \"inline\",\n"
        printf "    \"contents\": \"{\\\"package\\\": \\\"%s\\\", \\\"files\\\": {}}\",\n", sum
        printf "    \"dest\": \"cargo/vendor/%s\",\n    \"dest-filename\": \".cargo-checksum.json\"\n  }", dir
    }
    name = ver = src = sum = ""
}
BEGIN { print "[" }
/^\[\[package\]\]/ { flush() }
/^name = /     { name = $3; gsub(/"/, "", name) }
/^version = /  { ver = $3;  gsub(/"/, "", ver) }
/^source = /   { src = $3 }
/^checksum = / { sum = $3;  gsub(/"/, "", sum) }
END {
    flush()
    printf ",\n  {\n    \"type\": \"inline\",\n"
    printf "    \"contents\": \"[source.vendored-sources]\\ndirectory = \\\"cargo/vendor\\\"\\n\\n[source.crates-io]\\nreplace-with = \\\"vendored-sources\\\"\\n\",\n"
    printf "    \"dest\": \"cargo\",\n    \"dest-filename\": \"config.toml\"\n  }\n]\n"
}
' Cargo.lock > build-aux/cargo-sources.json
echo "wrote build-aux/cargo-sources.json"

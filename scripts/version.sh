#!/bin/sh
# Prints the current version, or sets a new one: scripts/version.sh 0.2.0
# The version lives in [workspace.package] in Cargo.toml; everything else reads it from there.
set -e
cd "$(dirname "$0")/.."
current=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
if [ "$1" = "--check-install" ]; then
    if ! awk -v local_version="$current" -v installed="$2" 'BEGIN {
        if (split(installed, a, /[.]/) != 3) exit 1
        split(local_version, b, /[.]/)
        for (i = 1; i <= 3; i++) {
            if (a[i] !~ /^[0-9]+$/) exit 1
            if (a[i]+0 != b[i]+0) exit (a[i]+0 > b[i]+0)
        }
    }'; then
        echo "Wiz $2 is installed. Skipping replacement with $current. Use scripts/bundle.sh --allow-downgrade to override." >&2
        exit 1
    fi
    exit 0
fi
if [ -z "$1" ]; then
    echo "$current"
    exit 0
fi
case "$1" in
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) echo "usage: $0 [MAJOR.MINOR.PATCH]" >&2; exit 1 ;;
esac
sed -i '' "s/^version = \"$current\"/version = \"$1\"/" Cargo.toml
cargo update --workspace --quiet
echo "$current -> $1. Commit, then tag with: git tag v$1"

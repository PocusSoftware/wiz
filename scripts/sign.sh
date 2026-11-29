#!/bin/sh
# Signs the three files of a draft release with the offline key and uploads the signatures:
# scripts/sign.sh 0.35.0. Run it after release.yml has built the draft and before publishing:
# the updater refuses any release without a valid signature.
set -e
cd "$(dirname "$0")/.."
case "$1" in
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) echo "usage: $0 MAJOR.MINOR.PATCH" >&2; exit 1 ;;
esac
KEY=${WIZ_SIGNING_KEY:-$HOME/.wiz-release/signing.key}
FILES="Wiz-macOS-arm64.zip Wiz-windows-x64.exe wiz-linux-x86_64.tar.gz"
DIR=$(mktemp -d)
trap 'rm -rf "$DIR"' EXIT
PATHS=""
for f in $FILES; do
    gh release download "v$1" --dir "$DIR" --pattern "$f"
    PATHS="$PATHS $DIR/$f"
done
cargo run --release -q -p wiz-core --example sign_release -- sign "$KEY" "$1" $PATHS
gh release upload "v$1" --clobber "$DIR"/*.sig

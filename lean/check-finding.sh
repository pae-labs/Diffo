#!/bin/sh
# Check a file that states a finding with Metatheory.lean, inside the Lean project it is about.
# Usage: sh check-finding.sh LEAN-PROJECT FILE.lean
# Metatheory.lean is compiled with the Lean version of that project, into a temporary directory.
set -e
export PATH=$HOME/.elan/bin:$PATH
HERE=$(cd "$(dirname "$0")" && pwd)
FILE=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
cd "$1"
VERSION=$(cat lean-toolchain)
OUT=$(mktemp -d "${TMPDIR:-/tmp}/metatheory.XXXXXX")
trap 'rm -r "$OUT"' EXIT
(cd "$HERE" && lean "+$VERSION" -o "$OUT/Metatheory.olean" Metatheory.lean > /dev/null)
LEAN_PATH=$OUT lake env lean "$FILE"

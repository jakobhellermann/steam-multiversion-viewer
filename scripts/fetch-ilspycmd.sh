#!/usr/bin/env bash
# Downloads the pinned Native AOT ilspycmd build for a NuGet runtime id
# (win-x64, linux-x64) into backend/sidecar/ for the packager.
#
# Bumping: change VERSION and both hashes (sha256 of the .nupkg).

set -euo pipefail

VERSION=11.2.0.10050
rid="${1:?usage: fetch-ilspycmd.sh <win-x64|linux-x64>}"
case "$rid" in
win-x64) sha=b67478eb22fedff149c37e7dd4512d716c5e1dbe7425a591ae8cf8eb773da158 exe=ilspycmd.exe ;;
linux-x64) sha=5be3af86839e93075d103e5b4fec73a637b8d70e49c97eaf043ebe55b7c7800d exe=ilspycmd ;;
*)
	echo "no prebuilt ilspycmd for $rid" >&2; exit 1
	;;
esac

out="$(dirname "$0")/../backend/sidecar"
mkdir -p "$out"
pkg="$(mktemp)"
trap 'rm -f "$pkg"' EXIT

curl -fsSL -o "$pkg" "https://www.nuget.org/api/v2/package/ilspycmd.$rid/$VERSION"
echo "$sha  $pkg" | sha256sum -c -
entry="tools/any/$rid/$exe"
py="$(command -v python3 || command -v python || true)"
if [ -z "$py" ]; then
	echo "python3/python not found" >&2
	exit 1
fi
"$py" -c 'import sys, zipfile; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read(sys.argv[2]))' \
	"$pkg" "$entry" >"$out/$exe"
chmod +x "$out/$exe"

#!/usr/bin/env bash
# Builds the macOS release archive on Linux and prints the dist manifest for it.
#
# dist refuses to cross-compile to macOS, and hosted macOS runners are often
# unavailable, so the release workflow runs this on a Linux runner instead of
# `dist build`. It makes the same archive dist would, then takes dist's own
# manifest for the target and adds the checksum and paths that `dist build`
# would have filled in, so the global and host jobs treat it like any other.
#
# Needs cargo-zigbuild and zig. Extra arguments go to `dist manifest`.
set -euo pipefail

target=aarch64-apple-darwin
name="sheepdg-$target"
out="$PWD/target/distrib"
mkdir -p "$out"

cargo zigbuild --release --locked --target "$target" >&2

stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/$name"
cp "target/$target/release/sheepdg" LICENSE README.md THIRD-PARTY-LICENSES "$stage/$name/"
tar -C "$stage" -cJf "$out/$name.tar.xz" "$name"

sum=$(sha256sum "$out/$name.tar.xz" | cut -d' ' -f1)
printf '%s *%s\n' "$sum" "$name.tar.xz" >"$out/$name.tar.xz.sha256"

dist manifest --artifacts=local --target="$target" --output-format=json "$@" |
  python3 -c '
import json, sys
sum_, archive, name = sys.argv[1:]
manifest = json.load(sys.stdin)
artifacts = manifest["artifacts"]
artifacts[name + ".tar.xz"]["checksums"] = {"sha256": sum_}
artifacts[name + ".tar.xz"]["path"] = archive
artifacts[name + ".tar.xz.sha256"]["path"] = archive + ".sha256"
manifest["upload_files"] = [archive, archive + ".sha256"]
json.dump(manifest, sys.stdout, indent=2)
' "$sum" "$out/$name.tar.xz" "$name"

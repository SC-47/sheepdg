#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
repo=$PWD
vhs=$(command -v vhs)
cargo build --locked --target-dir "$repo/target"
capture_dir=$(mktemp -d "$repo/target/sheepdg-vhs.XXXXXXXX")
trap 'rm -rf -- "$capture_dir"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

python3 -I scripts/screenshot-fixture.py "$capture_dir"
ln -s "$repo/target/debug/sheepdg" "$capture_dir/sheepdg"

for tape in "$repo"/docs/tapes/*.tape; do
    name=${tape##*/}
    (
        cd "$capture_dir"
        # Keep the recording browser and terminal server in the fixture too.
        env -i HOME="$capture_dir/home" PATH="$capture_dir/bin:$PATH" SHELL=/bin/bash \
            LANG=C.UTF-8 TERM=xterm-256color TMPDIR="$capture_dir/tmp" \
            XDG_CONFIG_HOME="$capture_dir/config" XDG_DATA_HOME="$capture_dir/data" \
            XDG_CACHE_HOME="$capture_dir/cache" XDG_STATE_HOME="$capture_dir/state" \
            XDG_RUNTIME_DIR="$capture_dir/runtime" \
            "$vhs" "$tape"
        if [[ ! -s "${name%.tape}.png" ]]; then
            printf 'VHS did not produce a screenshot for %s\n' "$name" >&2
            exit 1
        fi
    )
done

mkdir -p docs/screenshots
cp -- "$capture_dir"/*.png docs/screenshots/

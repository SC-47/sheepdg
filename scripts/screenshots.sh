#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
repo=$PWD
vhs=$(command -v vhs)
cargo build --locked --bin sheepdg --example fixture-peer --example screenshot-fixture --target-dir "$repo/target"
capture_dir=$(mktemp -d "$repo/target/vhs.XXXXXXXX")
trap 'rm -rf -- "$capture_dir"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

for language in en zh-TW; do
    fixture_dir="$capture_dir/$language"
    "$repo/target/debug/examples/screenshot-fixture" "$fixture_dir" "$language"
    ln -s "$repo/target/debug/sheepdg" "$fixture_dir/sheepdg"

    for tape in "$repo"/docs/tapes/*.tape; do
        name=${tape##*/}
        (
            cd "$fixture_dir"
            # Keep the recording browser and terminal server in the fixture too.
            env -i HOME="$fixture_dir/home" PATH="$fixture_dir/bin:$PATH" SHELL=/bin/bash \
                LANG=C.UTF-8 TERM=xterm-256color TMPDIR="$fixture_dir/tmp" \
                XDG_CONFIG_HOME="$fixture_dir/config" XDG_DATA_HOME="$fixture_dir/data" \
                XDG_CACHE_HOME="$fixture_dir/cache" XDG_STATE_HOME="$fixture_dir/state" \
                XDG_RUNTIME_DIR="$fixture_dir/runtime" \
                "$vhs" "$tape"
            if [[ ! -s "${name%.tape}.png" ]]; then
                printf 'VHS did not produce a %s screenshot for %s\n' "$language" "$name" >&2
                exit 1
            fi
        )
    done
done

for language in en zh-TW; do
    mkdir -p "docs/screenshots/$language"
    cp -- "$capture_dir/$language"/*.png "docs/screenshots/$language/"
done

rm -f -- docs/screenshots/*.png

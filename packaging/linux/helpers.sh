#!/bin/sh
# Prints the folder of desktop-look's helpers and their build.sh: gpui-helper's,
# as Cargo fetched it, or the checkout a .cargo/config.toml points at.
set -eu
cargo metadata --format-version 1 | grep -o '"manifest_path":"[^"]*/desktop-look/Cargo.toml"' | head -1 | cut -d'"' -f4 | sed 's|/Cargo.toml$|/helpers|'

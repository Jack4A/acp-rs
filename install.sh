#!/bin/sh
# Install this checkout's CLI, then run the interactive Agent chooser in the same step.
set -eu
sdk_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
install_root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-"$HOME/.cargo"}}
if ! command -v cargo >/dev/null 2>&1; then
    echo '需要 Rust/Cargo。请先安装 Rust，再运行本安装器。' >&2
    exit 1
fi
# Save stdin for the chooser; cargo itself must never consume terminal answers.
cargo install --path "$sdk_dir" --locked --bin agent-acp --root "$install_root" </dev/null
exec "$install_root/bin/agent-acp" setup "$@"

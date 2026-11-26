#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo run --release --locked -- --install-desktop
echo 'Installation complete. Open Bedrock Manager from the app menu.'

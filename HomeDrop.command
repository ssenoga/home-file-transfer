#!/bin/zsh
set -e
cd "${0:A:h}"
source "$HOME/.cargo/env" 2>/dev/null || true
exec cargo run --locked

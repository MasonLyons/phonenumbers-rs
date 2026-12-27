#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
export CARGO_TERM_COLOR=never

cargo bench --locked --quiet -p phonenumbers-rs --bench autoresearch

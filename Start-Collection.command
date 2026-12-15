#!/bin/bash
# Explicit local configuration, independent of the caller's working directory.
set -euo pipefail
umask 077
cd "$(dirname "$0")"
export DG_PAPER_ORDERS=0 DG_PAPER_AUTOMATION=0
for program in ./target/aarch64-apple-darwin/release/DeepGreen ./DeepGreen.app/Contents/MacOS/DeepGreen ./DeepGreen; do
    if [[ -x "$program" ]]; then
        if [[ -f .env && "${1:-}" != --no-env && "${1:-}" != --env-file ]]; then
            exec "$program" --env-file "$PWD/.env" "$@"
        fi
        exec "$program" "$@"
    fi
done
echo 'Build DeepGreen or place this launcher beside DeepGreen.app.' >&2
exit 1

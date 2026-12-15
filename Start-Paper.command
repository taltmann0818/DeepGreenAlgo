#!/bin/bash
# Run as a separate process. Credentials are read from the terminal only.
if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then
    echo 'Run this script directly instead of sourcing it.' >&2
    return 1
fi
set -euo pipefail
umask 077
cd "$(dirname "$0")"
program="./target/aarch64-apple-darwin/release/DeepGreen"
if [[ ! -x "$program" ]]; then program=./DeepGreen.app/Contents/MacOS/DeepGreen; fi
if [[ ! -x "$program" ]]; then program=./DeepGreen; fi
if [[ ! -x "$program" ]]; then
    echo 'Build with ./Build-macOS.sh or place this launcher beside DeepGreen.app or DeepGreen.' >&2
    exit 1
fi
export DG_PAPER_ORDERS=0 DG_PAPER_AUTOMATION=0
mode="${1:-Monitor}"
case "$mode" in
    Monitor) ;;
    Confirm) export DG_PAPER_ORDERS=1 ;;
    Automatic) export DG_PAPER_ORDERS=1 DG_PAPER_AUTOMATION=1 ;;
    *) echo 'Usage: ./Start-Paper.command [Monitor|Confirm|Automatic] [DeepGreen options]' >&2; exit 1 ;;
esac
if [[ $# -gt 0 ]]; then shift; fi
if [[ ! -t 0 ]]; then
    echo 'Run interactively in Terminal to enter paper credentials.' >&2
    exit 1
fi
printf 'DeepGreen  |  Alpaca Paper  |  %s\n' "$mode"
IFS= read -r -s -p 'Paper key ID  ' DG_ALPACA_PAPER_KEY
printf '\n'
IFS= read -r -s -p 'Paper secret  ' DG_ALPACA_PAPER_SECRET
printf '\n'
if [[ -z "$DG_ALPACA_PAPER_KEY" || -z "$DG_ALPACA_PAPER_SECRET" ]]; then
    echo 'Both paper credentials are required.' >&2
    exit 1
fi
export DG_ALPACA_PAPER_KEY DG_ALPACA_PAPER_SECRET
exec "$program" "$@"


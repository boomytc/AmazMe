#!/bin/bash
set -euo pipefail
root="$(cd "$(dirname "$0")" && pwd -P)"
if [[ "${1:-}" == native ]]; then shift; fi
exec "$root/native/run.sh" "$@"

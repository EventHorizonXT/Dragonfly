#!/usr/bin/env bash
set -euo pipefail

# Keep the packaging/CI entry point stable. Do not import Python modules from
# the current directory (which may be the downloaded release directory).
exec python3 -I "$(dirname "${BASH_SOURCE[0]}")/verify_release_artifacts.py" "$@"

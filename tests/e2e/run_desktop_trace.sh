#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

echo "==> Running OmniBox Desktop / TV / Mobile headless UI trace suite (nsh test --trace)"
nsh test apps/nsh-app --trace

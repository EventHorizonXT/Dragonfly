#!/usr/bin/env bash
set -euo pipefail

TAG="${1:-}"
if [[ -z "$TAG" ]]; then
  echo "Usage: $0 <tag> (e.g. v26.12.22 or v26.12.22_fix1)" >&2
  exit 1
fi

TAG_REGEX='^v([0-9]{2})\.(0[1-9]|1[0-2])\.(0[1-9]|[12][0-9]|3[01])(_fix([1-9][0-9]*))?$'
if [[ ! "$TAG" =~ $TAG_REGEX ]]; then
  echo "ERROR: Invalid Dragonfly release tag '$TAG'." >&2
  echo "Expected vYY.MM.DD (daily release) or vYY.MM.DD_fixN (emergency security hotfix only)." >&2
  exit 1
fi

BASE_TAG="v${BASH_REMATCH[1]}.${BASH_REMATCH[2]}.${BASH_REMATCH[3]}"
FIX_SUFFIX="${BASH_REMATCH[4]:-}"
FIX_NUM="${BASH_REMATCH[5]:-}"

EXISTING_TAGS="$(git tag -l "${BASE_TAG}*")"

if [[ -z "$FIX_SUFFIX" ]]; then
  # Regular daily release: reject if another regular tag for this date already exists
  if git rev-parse -q --verify "refs/tags/${BASE_TAG}" >/dev/null 2>&1; then
    if [[ "${ALLOW_EXISTING_TAG:-0}" != "1" ]]; then
      echo "ERROR: Daily release '${BASE_TAG}' already exists." >&2
      echo "Policy: At most 1 regular release per day. Hold non-urgent commits for the next release day," >&2
      echo "or use '${BASE_TAG}_fix1' strictly for emergency security hotfixes." >&2
      exit 1
    fi
  fi
  echo "OK: '${TAG}' is a valid daily release tag."
else
  # Emergency security hotfix: base daily release must already exist
  if ! git rev-parse -q --verify "refs/tags/${BASE_TAG}" >/dev/null 2>&1; then
    echo "ERROR: Emergency hotfix '${TAG}' requires base daily release '${BASE_TAG}' to exist first." >&2
    exit 1
  fi
  if (( FIX_NUM > 1 )); then
    PREV_FIX="${BASE_TAG}_fix$((FIX_NUM - 1))"
    if ! git rev-parse -q --verify "refs/tags/${PREV_FIX}" >/dev/null 2>&1; then
      echo "ERROR: Hotfix sequence gap: expected '${PREV_FIX}' before '${TAG}'." >&2
      exit 1
    fi
  fi
  echo "OK: '${TAG}' is a valid emergency security hotfix tag (base: ${BASE_TAG}, existing: ${EXISTING_TAGS:-none})."
fi

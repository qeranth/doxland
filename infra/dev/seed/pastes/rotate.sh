#!/usr/bin/env bash
set -euo pipefail

dir=${1:?usage: rotate.sh DIR [KEEP]}
keep=${2:-7}

mapfile -t files < <(find "$dir" -maxdepth 1 -name 'backup-*.tar.zst' -printf '%T@ %p\n' | sort -rn | cut -d' ' -f2-)
for f in "${files[@]:keep}"; do
  rm -f -- "$f"
  echo "removed $f"
done

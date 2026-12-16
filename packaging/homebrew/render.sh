#!/usr/bin/env bash
# Render the Homebrew formula for a release.
# Usage: render.sh VERSION DIST_DIR > bailee.rb
# DIST_DIR holds bailee-vVERSION-<target>.tar.gz.sha256 files.
set -euo pipefail

version="$1"
dist="$2"
formula="$(cat "$(dirname "$0")/bailee.rb.in")"
formula="${formula//@VERSION@/$version}"

for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
  sum_file="$dist/bailee-v$version-$target.tar.gz.sha256"
  [[ -f "$sum_file" ]] || { echo "missing $sum_file" >&2; exit 1; }
  sha="$(cut -d' ' -f1 < "$sum_file")"
  formula="${formula//@SHA256_$target@/$sha}"
done

if grep -q '@[A-Z0-9_a-z-]*@' <<<"$formula"; then
  echo "unreplaced placeholders left in formula" >&2
  exit 1
fi
printf '%s\n' "$formula"

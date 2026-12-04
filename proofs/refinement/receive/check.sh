#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
out="$(mktemp -d "${TMPDIR:-/tmp}/hibana-receive-proofs.XXXXXXXX")"
trap 'rm -rf "$out"' EXIT

# Use repository-relative source locations in emitted MIR on every host.
cd "$root"
rustc +"${TOOLCHAIN:-stable}" --edition=2024 --crate-type=rlib --crate-name hibana \
  --emit="mir=$out/hibana.mir" src/lib.rs
python3 "$here/mir.py" "$out/hibana.mir" "$out/Image.lean"

export ELAN_TOOLCHAIN="$(cat "$root/proofs/lean/lean-toolchain")"
lean_bin="$(dirname "$(elan which lean)")"
export LEAN_PATH="$out"
cd "$out"
for module in FreeGaps ParkedBytes LayoutHistory HeldSpan PublishedClose PublishedQueue Rollback \
              SerialGraph SerialRetirement AccessOwners Retention Image OwnershipBridge \
              StoredSendUnlink AcceptedTransfer; do
  if [[ "$module" != Image ]]; then
    cp "$here/$module.lean" .
  fi
  LEAN_BIN="$lean_bin/lean" bash "$root/.github/scripts/lib/supplemental_proofs_tool.sh" \
    module "$module.lean" "$module.olean"
  "$lean_bin/leanchecker" -v "$module"
done

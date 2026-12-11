#!/bin/bash
# Replicates `just build-contracts` (scripts/tasks.nu) for the ten components; prints sha256 of each
# built component next to the committed fixture's.
set -e
cd /home/user/alt-canton
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
host=$(rustc -vV | sed -n 's/^host: //p')
sysroot=$(rustc --print sysroot)
linker="$sysroot/lib/rustlib/$host/bin/wasm-component-ld"
cargo_home=$(realpath ${CARGO_HOME:-$HOME/.cargo})
rust_src="$sysroot/lib/rustlib/src/rust"
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
out=$1; mkdir -p $out
for pf in asset-guest:asset counter-guest:counter disclosure-guest:disclosure iou-guest:iou market-guest:market ticket-guest:ticket token-guest:token token-1-1-guest:token_1_1 iface-probe-guest:iface_probe probes-guest:probes; do
  p=${pf%%:*}; f=${pf##*:}
  cargo build -q --release --target wasm32-unknown-unknown -p $p \
    --config "target.wasm32-unknown-unknown.linker=\"$linker\"" \
    --config "target.wasm32-unknown-unknown.rustflags=[\"--remap-path-prefix=$cargo_home=/cargo\", \"--remap-path-prefix=$rust_src=/rustc/$commit\"]" \
    --config 'profile.release.strip="symbols"' --config 'profile.release.overflow-checks=true'
  lib=${p//-/_}
  cp target/wasm32-unknown-unknown/release/$lib.wasm $out/$f.wasm
  echo "$f built=$(sha256sum < $out/$f.wasm | cut -c1-16) committed=$(sha256sum < crates/altcanton-execution/tests/fixtures/$f.wasm | cut -c1-16)"
done

#!/bin/bash
# Builds /tmp/proto426/guest for wasm32 as a component; prints the compiler's errors.
cd /tmp/proto426/guest
sysroot=$(rustc --print sysroot); host=$(rustc -vV | sed -n 's/^host: //p')
CARGO_INCREMENTAL=0 cargo build -q --release --target wasm32-unknown-unknown --config "target.wasm32-unknown-unknown.linker=\"$sysroot/lib/rustlib/$host/bin/wasm-component-ld\"" 2>&1

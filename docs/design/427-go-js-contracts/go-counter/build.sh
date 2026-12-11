#!/usr/bin/env bash
# Builds the Go counter of issue #427 into a contract component, from this folder.
#
# Needs: Docker, Go (1.24 or newer, for the bindings generator only), wasm-tools 1.264.0
# (`cargo install --locked wasm-tools@1.264.0`) and Node with npm (for binaryen's wasm-opt).
# Writes everything into ./out. Run from anywhere; it works in a scratch copy of this folder.
#
# Usage: build.sh [opt]   where opt is z (default, smallest) or 2 (fastest)
set -euo pipefail
cd "$(dirname "$0")"
OPT_LEVEL="${1:-z}"

# Pinned tools. The image digest is the one measured on 2026-12-11.
TINYGO_IMAGE="tinygo/tinygo:0.45.0@sha256:55310a4043437608fe15e75b8dfbd4df2681664e9d563b38d3e9d60f138a1353"
WIT_BINDGEN_GO="go.bytecodealliance.org/cmd/wit-bindgen-go@v0.7.0"
BINARYEN_VERSION="132.0.0"
WIT_DIR="../../../../crates/altcanton-execution/wit"

mkdir -p out wit && chmod 777 out
cp "$WIT_DIR/contract.wit" wit/

# 1. Bindings for our WIT. wit-bindgen-go is the generator for TinyGo; its successor,
#    componentize-go, targets big Go and WASI 0.2 instead.
go run "$WIT_BINDGEN_GO" generate --world contract --out gen ./wit
go mod vendor

# 2. TinyGo's bare target: no WASI, no scheduler, the "leaking" GC (nothing is freed, and
#    the host makes a fresh instance per call, so nothing needs to be).
docker run --rm -v "$PWD":/src -w /src -e GOFLAGS=-mod=vendor -e HOME=/tmp "$TINYGO_IMAGE" \
  tinygo build -target=wasm-unknown -no-debug -opt="$OPT_LEVEL" -o out/counter.core.wasm .

# 3. TinyGo's runtime exports fminimum, fminimumf, fmaximum and fmaximumf (src/runtime/float.go,
#    `//export`), so they survive dead-code elimination and carry f32/f64 types. Nothing in the
#    contract calls them. Drop the four exports, then let wasm-opt remove what nothing reaches.
wasm-tools print out/counter.core.wasm | grep -vE '\(export "f(min|max)imumf?"' > out/counter.nofloat.wat
wasm-tools parse out/counter.nofloat.wat -o out/counter.nofloat.wasm
[ -x out/node_modules/.bin/wasm-opt ] || (cd out && npm init -y >/dev/null && npm i "binaryen@$BINARYEN_VERSION" >/dev/null)
out/node_modules/.bin/wasm-opt --enable-sign-ext --enable-nontrapping-float-to-int --enable-mutable-globals \
  --remove-unused-module-elements out/counter.nofloat.wasm -o out/counter.stripped.wasm

# 4. Wrap the core module as a component of our world.
wasm-tools component embed wit --world contract out/counter.stripped.wasm -o out/counter.embed.wasm
wasm-tools component new out/counter.embed.wasm -o out/counter.wasm
sha256sum out/counter.wasm

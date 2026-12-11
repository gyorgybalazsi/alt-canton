# #426 prototype (throwaway, never to merge)

The branch's one code change is in `crates/altcanton-contract-macros/src/author.rs`:
`#[template]` emits one associated function per field, `fn owner(this: &Cash) -> &Party`, and a
bare name in a party clause calls it (`Self::owner(self)` in a template,
`<Self::Tpl>::owner(__tpl)` in a choice); a function path (`Cash::owner`, `crate::f`) is applied
to the contract.

- `guest/` is a scratch guest outside the workspace (its `Cargo.toml` names the checkout at
  `/home/user/alt-canton`). Copy `guest/src/pass.rs` or one of `cases/*.rs` to `guest/src/lib.rs`
  and run `b.sh` (wasm32 component build) or `cargo test` in `guest/`. The scripts assume the
  folder sits at `/tmp/proto426`.
- `build.sh <out>` rebuilds the ten fixtures as `just build-contracts` does and prints each hash
  beside the committed one.
- `lsif_defs.py <dump> <lib.rs>` reads a `rust-analyzer lsif` dump and prints where each name in a
  `#[template]`/`#[choice]` attribute resolves.

The report is `docs/design/426-party-field-functions.md` on branch `research-party-field-functions-426`.

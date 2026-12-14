# Write your first contract

In this tutorial you write a small multi-party contract in Rust and test it on a mock ledger. A
bank offers Alice an asset, and Alice accepts or declines it. Along the way you meet the ideas
every alt-canton contract uses: templates, signatories and observers, choices and their
controllers, and the authorization rule that makes a multi-party contract safe.

It takes about twenty minutes. You need the repository cloned and the pinned Rust toolchain, as in
[Getting started](getting-started.md); you do not need Docker or SurrealDB. If you know Daml, this
is the propose-and-accept pattern, written in Rust.

The finished contract is in the repository as
[`example-contracts/tutorial-offer`](https://github.com/gyorgybalazsi/alt-canton/tree/main/example-contracts/tutorial-offer),
and CI runs its tests, so every listing on this page compiles. Follow along in a crate of your own.

## 1. Create the crate

Contracts live under `example-contracts/`, and every folder there is a member of the workspace.
Create one:

```sh
cargo new --lib example-contracts/my-offer
```

Replace `example-contracts/my-offer/Cargo.toml` with:

```toml
[package]
name = "my-offer"
version = "0.1.0"
edition = "2024"
license.workspace = true

[dependencies]
altcanton-contract = { path = "../../crates/altcanton-contract" }

[dev-dependencies]
altcanton-contract = { path = "../../crates/altcanton-contract", features = ["testing"] }

[package.metadata.altcanton]
guest = true
```

`altcanton-contract` is the whole contract API. Its `testing` feature adds a mock ledger, and as a
dev-dependency it reaches your tests but never your contract. The last two lines register the crate
as a *guest* (code that runs inside the ledger's sandbox), which the repository's lint and build
tasks require of every crate in this folder.

## 2. Declare the module

Open `src/lib.rs` and replace its contents with:

```rust,ignore
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:module}}
```

A contract is `no_std` Rust: it has no access to the clock, files, the network or randomness,
because every participant that validates it must get exactly the same result. The
`cfg_attr` line makes that so for the contract while letting its tests use the standard library.
[Smart contracts in WASM](../concepts/contracts.md) explains why. `#![forbid(unsafe_code)]` is
required too.

`module!` names your package's *module*, `tutorial`, and its version. Every template in the crate
belongs to that module, so the ledger knows the asset below as `tutorial#Asset`. If you later add your crate to the
same network as `tutorial-offer`, give it a module name of its own.

## 3. Write the asset

A *template* is the type of a contract. Add the asset:

```rust,ignore
{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:asset}}
```

The `#[template]` attribute says who stands behind each contract:

- **Signatories** must authorize its creation, and are bound by it. This asset has two, the issuer
  and the owner, so neither can create it alone.
- **`ensure`** is the precondition. A contract that fails it is never created, and the message
  explains why.

## 4. Write the offer

Since the asset needs both signatures, the bank cannot simply create one for Alice. It creates an
offer instead, which only the bank signs:

```rust,ignore
{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:offer}}
```

Alice is an **observer**: she is not bound by the offer, but she sees it, which she must in order
to act on it. A party that is a signatory or an observer of a contract is one of its
*stakeholders*.

## 5. Let Alice accept

A contract never changes once created. A *choice* is the only way to act on one: it can archive
the contract, create others, or both. Add the choice Alice uses to accept:

```rust,ignore
{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:accept}}
```

- The choice's argument is a struct, here an empty one. `#[derive(Payload)]` lets it cross the
  boundary between the ledger and the contract.
- `controller(owner)` says who may exercise it: the offer's owner, Alice.
- A choice is *consuming* by default: exercising it archives the offer, so it can be accepted only
  once.
- The body receives the ledger, `l`, and the offer's data, and creates the asset. It returns an
  `Update<ContractId<Asset>>`: either the new asset's id, typed by its template, or a refusal
  that aborts the whole transaction.

The asset's creation needs the issuer's and the owner's authority. Inside the choice body it has
both: the bank's, because the bank signed the offer being exercised, and Alice's, because she is
exercising it. This is Canton's authorization rule. A choice's consequences are authorized by the
signatories of the contract it acts on and by the choice's controllers, and by nothing else.

Add a way to decline as well:

```rust,ignore
{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:decline}}
```

`Decline` creates nothing and returns `()`. Because it is consuming, exercising it archives the
offer.

Build the crate to check it compiles:

```sh
cargo build -p my-offer
```

## 6. Test it on the mock ledger

`MockLedger` runs templates and choices natively, with the ledger's authorization and
precondition rules, so you can test a contract without a network. Add a test module to the end
of the file:

```rust,ignore
#[cfg(test)]
mod tests {
{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:test_setup}}

{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:test_accept}}
}
```

`create_as` and `exercise_as` submit as the parties you name, as a participant would for its
parties. Run it:

```sh
cargo test -p my-offer
```

```text
test tests::the_owner_accepts_and_the_asset_has_both_signatories ... ok
```

## 7. Test what must fail

A contract's value lies as much in what it refuses as in what it allows. Add these tests inside
the same module:

```rust,ignore
{{#include ../../../../example-contracts/tutorial-offer/src/lib.rs:test_refusals}}
```

Run `cargo test -p my-offer` again. All six pass, and each failure carries a message that names
the rule:

| Test | Refused because | Message |
|---|---|---|
| `nobody_creates_an_asset_alone` | The bank alone cannot create an asset Alice must sign | `create tutorial#Asset: signatory alice not authorized` |
| `only_the_owner_accepts` | Only the controller may exercise a choice | `exercise Accept on …: controller alice not authorized` |
| `an_offer_is_accepted_once` | `Accept` consumed the offer | `contract … is archived` |
| `an_asset_needs_a_description` | The asset's `ensure` failed | `an asset needs a description` |

These messages are the mock ledger's; a participant words them differently, but refuses the same
things. On a real network each of these refusals happens at the submitting participant, and every
confirming participant checks the same rules again when it re-runs the contract.

## What you built

You wrote two templates and two choices, and showed with tests that:

- a contract with two signatories needs both to agree, which the propose-and-accept pattern
  arranges;
- a choice's controller, and nobody else, may exercise it;
- a consuming choice archives its contract;
- a precondition guards every creation.

When you are done, delete your crate (`rm -r example-contracts/my-offer`), because every folder
under `example-contracts/` joins the workspace, and restore `Cargo.lock` with
`git checkout Cargo.lock`.

## Next steps

- To run a contract on the ledger, it must be compiled to a WebAssembly component and listed in a
  `guest!` invocation. [`example-contracts/counter`](https://github.com/gyorgybalazsi/alt-canton/tree/main/example-contracts/counter)
  shows a complete component, and `just build-contracts` builds the example components.
- [The contract language reference](../reference/contract-language.md) covers everything a
  contract can do: fetching other contracts, nonconsuming choices, interfaces, nested values,
  ledger time, and calling contracts in other packages.
- [Running the demos](demos.md) shows contracts running across participants, where each one sees
  only its own part of the ledger.

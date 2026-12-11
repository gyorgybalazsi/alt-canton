# #427 — Contracts in Go (TinyGo) and JavaScript (Porffor)

**Issue:** [#427](https://github.com/gyorgybalazsi/alt-canton/issues/427), can contracts be written
in Go and in JavaScript as well as in Rust, behind an opt-in feature flag, without weakening what
the host guarantees?

**Status:** research report, 2026-12-11 (day shift), decided the same day (section 11). No code on
`main` changes. The prototype code sits beside this file, in
[`427-go-js-contracts/`](427-go-js-contracts/). Section numbers here are this report's
own: a bare section sign in this repository names the 3d design spec.

**What was run.** Every verdict below comes from the repository's own load check,
`altcanton_execution::admission::admit`, and from loading the component in `ComponentRegistry`
through `Interpreter::new`, at `09cb2af` (main). A scratch integration test,
[`probe/zz_lang_probe.rs`](427-go-js-contracts/probe/zz_lang_probe.rs), runs one component through
both, then runs the counter's create and choices through the real interpreter. A two-line patch,
[`probe/instrumentation.patch`](427-go-js-contracts/probe/instrumentation.patch), prints the fuel
each store spends and the bytes of the `schema()` export; it was applied for the runs and is not
part of this PR.

**Tools, as run in the cloud container on linux-amd64:**

| Tool | Version | Where from |
|---|---|---|
| TinyGo | 0.45.0 (Go 1.27.4, LLVM 22.1.4), the latest release | Docker image `tinygo/tinygo:0.45.0@sha256:55310a40…8a1353` |
| wit-bindgen-go | v0.7.0 (`go.bytecodealliance.org/cmd/wit-bindgen-go`) | Go module proxy |
| `go.bytecodealliance.org/cm` | v0.3.0, the version the generated bindings import | Go module proxy |
| wasm-tools | 1.264.0 | crates.io |
| binaryen (wasm-opt) | 132.0.0 | npm |
| Porffor | 0.61.13, the last release with a Wasm target, and 0.0.0-alpha.27 (2026-11-28), the newest | npm |
| ComponentizeJS | 0.25.0 | npm |
| AssemblyScript | 0.28.21 | npm |
| Rust | 1.100.0, the repository's pin | `rust-toolchain.toml` |

---

## 1. Recommendation

**Go: feasible, for a subset, behind a flag; we recommend recording the result and building it only
when a user asks for Go** (section 11, question 1). A Go counter built by TinyGo's bare `wasm-unknown` target
passes the load check after one post-processing step, loads in the registry, and produces the same
transactions as the Rust counter: the same create, the same consuming exercise, the same nested
exercise, the same authorization refusal. It costs about a fifth of the Rust guest's fuel and is a
fifteenth of its size (section 5), though the Go version decodes payloads far less strictly, so the
fuel figures are not like for like. Its build reproduces byte for byte. What it lacks is everything
the Rust SDK gives the author: a Go contract wraps on overflow, has no typed contract ids, writes its
own payload encoding (TinyGo's plain `int` is 32 bits on this target), and its `schema()` is a second copy of its types that nothing checks against
its behaviour (section 7). The subset is "TinyGo on `wasm-unknown`, with the leaking GC, through a
Go SDK that is still to be written".

**JavaScript: no-go.** No route we measured gets a JavaScript contract past the no-float rule:
Porffor and ComponentizeJS (SpiderMonkey). We did not try QuickJS-based tools such as Javy, but the
reason is general: JavaScript's `Number` is an IEEE `f64`, so any engine or compiler that
implements it carries float instructions, and a contract that used only `BigInt` would still run
inside an engine that implements `Number`. Porffor 0.61.13's output carries 910 `f64.const` and 137 `f64.add` for a three-function
counter; its `--valtype=i32` mode drops the floats only for code that never touches a builtin, gives
`count + 1` 32-bit wrapping semantics, which is not JavaScript any more, and emits an invalid module
as soon as a builtin such as `Error` is reached. Porffor's current line no longer emits Wasm at all:
since 0.0.0-alpha.6 (2026-09-17) it compiles JavaScript to C. ComponentizeJS, which embeds
SpiderMonkey, is refused for floats as well, at 11 MB (section 4). Relaxing the no-float rule for
JavaScript would trade the rule's reason, identical results on every participant, for one
language; we recommend against it.

**AssemblyScript is the JavaScript-family option that could work.** It is TypeScript-shaped, not
JavaScript: it has `i64` and no implicit floats. A three-function counter compiled to 239 bytes with
no float instruction and one import, `env.abort`, which a build flag can rename. It has no WIT
bindings generator, so it would need its own canonical-ABI glue, as the Go prototype needed a
`cabi_realloc`. We measured only that much and do not recommend building it now (section 4.4).

## 2. The rules a component must pass

`admission.rs` refuses a component that

1. imports anything but `alt:contract/ledger@0.1.0` (and the type aliases a world's `use` makes);
2. uses a float, in a type or an instruction (`FLOATS` and `SATURATING_FLOAT_TO_INT` off);
3. uses SIMD;
4. uses threads, shared memory, atomics or the component model's async builtins; or
5. uses GC Wasm.

Rules 2 to 5 run as wasmparser's validator with those features off, over every nested core module.
Then `ComponentRegistry` instantiates the component and calls `module()`, `version()` and `schema()`;
a component that lacks an export of today's `contract.wit`, or whose schema does not decode, is
refused there.

## 3. Go through TinyGo

### 3.1 What was built

[`go-counter/main.go`](427-go-js-contracts/go-counter/main.go) is the Rust `counter` guest written
by hand in Go: the template `Counter { owner: Party, count: Int }`, the choices `Increment`
(consuming), `IncrementOther` (a nested exercise) and `Recur`, the implicit `Archive`, the
precondition `count >= 0` with the same message, and every interface export answering "no
interfaces". It also has one probe choice, `MapOrder`, for section 6, which the schema does not
list. [`go-counter/build.sh`](427-go-js-contracts/go-counter/build.sh) is the whole pipeline:

```sh
go run go.bytecodealliance.org/cmd/wit-bindgen-go@v0.7.0 generate --world contract --out gen ./wit
go mod vendor
docker run … tinygo/tinygo:0.45.0@sha256:… \
  tinygo build -target=wasm-unknown -no-debug -opt=z -o out/counter.core.wasm .
wasm-tools print … | grep -vE '\(export "f(min|max)imumf?"' > …    # section 3.3
wasm-opt --remove-unused-module-elements …
wasm-tools component embed wit --world contract … && wasm-tools component new …
```

TinyGo's `wasm-unknown` target is the bare one the issue names: no WASI, `scheduler: none`,
`gc: leaking`, `libc: wasmbuiltins`, CPU `mvp` with `+nontrapping-fptoint,+sign-ext`. Its runtime
answers `time.Now()` with the epoch and reads no randomness (`src/runtime/runtime_tinygowasm_unknown.go`
at `v0.45.0`).

### 3.2 Bindings for our WIT

`wit-bindgen-go` v0.7.0 reads `contract.wit` unchanged and generates both halves:
`ledger.Create`, `ledger.Fetch`, `ledger.Exercise` and the rest as `//go:wasmimport` functions, and
an `Exports` struct with one Go function per export, which TinyGo lowers with `//go:wasmexport`. The
generated code needs only the small `cm` package for WIT's lists, options, results and variants.

Two things were missing, and the prototype adds each by hand:

- **`cabi_realloc`.** The canonical ABI needs the guest to export an allocator so the host can pass
  strings and lists in. TinyGo provides one on its `wasip2` target only, and `cm` provides none.
  [`go-counter/realloc.go`](427-go-js-contracts/go-counter/realloc.go) is 13 lines. Under the
  leaking GC it is safe: nothing is ever freed, and the host makes a fresh instance per call.
- **A type mismatch between import and export.** The generated `ledger.Exercise` returns
  `cm.Result[ledger.ValueShape, …]` and the export expects `cm.Result[contract.ValueShape, …]`, the
  same WIT type under two Go shapes, so relaying a nested exercise's result needs a 6-line copy.

The bindings' successor, `componentize-go` (with `go.bytecodealliance.org/pkg`), targets big Go and
WASI 0.2, so we expect rule 1 to refuse its output; we did not build with it. `wit-bindgen-go` is the
generator that fits.

`module()` and `version()` are one-line functions. **`schema()` is the hard one**: it must return
the canonical bytes of `altcanton-schema-v2`, which the Rust `module!` and `#[derive(Payload)]`
compute from the types. The prototype returns the Rust counter's own bytes, copied as a hex string,
which the registry accepted. A Go SDK would have to generate them, from struct tags or a code
generator, in the same byte convention (`altcanton-model::canon`).

### 3.3 The load check, rule by rule

| Rule | Raw TinyGo output | After the post-processing step |
|---|---|---|
| 1. Imports | Passes. The core module imports only `alt:contract/ledger@0.1.0` `create`, `exercise` and `abort`, so the component imports only the ledger. | Passes. |
| 2. Floats | **Refused.** `admit` answers: `it uses a wasm feature a contract may not (floats, SIMD, threads or async): floating-point support is disabled (at offset 0x265)`. The cause is four functions TinyGo's runtime exports, `fminimum`, `fminimumf`, `fmaximum` and `fmaximumf` (`src/runtime/float.go`, `//export`), whose types are `(f64, f64) -> f64` and `(f32, f32) -> f32`. Exports survive dead-code elimination, so they stay though nothing calls them. No float instruction appears anywhere else, and no `trunc_sat`, although the target enables `nontrapping-fptoint`. | **Passes**: `admit: ok`. The step deletes the four export lines from the text form, reassembles, and runs `wasm-opt --remove-unused-module-elements`, which drops the four functions and their two types. |
| 3. SIMD | Passes (CPU `mvp`). | Passes. |
| 4. Threads, atomics, async | Passes (`scheduler: none`). | Passes. |
| 5. GC Wasm | Passes. TinyGo's collectors, `leaking` and `conservative`, both live in linear memory. | Passes. |
| Registry | — | **Loads**: `registry: ok`. `module()`, `version()` and `schema()` answer, and the schema decodes. |

The same holds at `-opt=2` and with `-gc=conservative`. A TinyGo flag that removes the four exports
does not exist; the cleaner fix is a one-line upstream change (unexport them on `wasm_unknown`), and
until then the post-processing step is pinned in the build.

### 3.4 Running it

Through the real interpreter, with the probe's inputs (the full output is in the probe's log lines;
the Go component's package id is `11a6debb…`, the Rust one's `091478b6…`):

| Command | Rust counter | Go counter |
|---|---|---|
| create `Counter { owner: alice, count: 0 }` | one root `Create`, signatory alice | the same, with the same salt; the id differs only because the package does |
| create with `count: -1` | `Reject("Precondition on counter#Counter failed: count must be >= 0")` | the same reason |
| `Increment` on `count: 4` | consuming `Exercise` with one `Create` of `count: 5` | the same tree |
| `IncrementOther` on another counter | non-consuming `Exercise` whose consequence is the nested consuming `Increment` | the same tree |
| `Increment` submitted by bob | `Reject("Exercise of Increment on counter#Counter is not authorized: its controllers need the authority of alice, which this context lacks")` | the same reason |
| `Increment` on `count: i64::MAX` | trap, `contract aborted: Int overflow: add of 9223372036854775807 and 1` | trap, `contract aborted: attempt to add with overflow`, from the hand-written check |
| the same, with the hand-written check removed | — | trap, `Precondition on counter#Counter failed: count must be >= 0`: Go wrapped to `i64::MIN` silently, and only this contract's precondition caught it |

The last row is the author-side gap in one line: the host stays safe either way, but the contract's
own users get a wrong count unless the author remembers the check.

### 3.5 Reproducibility

The committed source built at `-opt=z` gives the core module `958ad3a9…` (16,482 bytes) and the
component `11a6debb…`, which is also the package id the interpreter reported. That held in the
working folder, in two `build.sh` runs in a scratch copy, and in the reviewer's own clean run in
another folder. An earlier source, before the `MapOrder` probe, gave the same core `d77afaaa…` when
built at two different container paths. The post-processing step is
deterministic for fixed flags; adding `--enable-bulk-memory` to `wasm-opt` changed the bytes,
because it rewrites the target-features section, so the recipe pins the flags.

## 4. JavaScript

**No JavaScript counter equivalent to the Rust guest was built.** Every JavaScript output we
produced is refused at rule 2 before WIT exports could matter, and no JavaScript toolchain we found
generates bindings for our world without an engine that uses floats. So the inputs here are the
smallest programs that show each refusal, not a full counter, and section 5 has no JavaScript
column: nothing loads, so there is no fuel to measure.

### 4.1 Porffor 0.61.13, the last Wasm release

`porf wasm -O1 --module counter.js counter.wasm` on
[`js/counter.js`](427-go-js-contracts/js/counter.js) (a precondition, an increment with a
`MAX_SAFE_INTEGER` check that throws, and a signatory function) gives a 29.7 KB core module with no
imports, multi-value returns, an exception tag, and these float instructions:

```
910 f64.const   153 f64.eq   138 i32.trunc_sat_f64_s   137 f64.add   123 i32.trunc_sat_f64_u
104 f64.convert_i32_s   101 f64.convert_i32_u   43 f64.lt   40 f64.sub   38 f64.mul   29 f64.div …
```

Even the one-line [`js/pure.js`](427-go-js-contracts/js/pure.js), `return count + 1`, compiles to
`f64.const 1; f64.add`, and Porffor passes every value as an `(f64, i32)` pair of value and type
tag. Wrapped as a component (`wasm-tools component embed` with an empty world, then
`component new`, so the real check reads it), both are refused:
`it uses a wasm feature a contract may not (floats, SIMD, threads or async): floating-point support
is disabled (at offset 0x16)` and `(at offset 0x18)`.

**`--valtype=i32`**, which Porffor's help calls "not well supported", turns `pure.js` into a
float-free module, which `admit` accepts. But `count + 1` is then `i32.add`: a 32-bit wrapping add,
not JavaScript's arithmetic. And `counter.js` under `--valtype=i32` still carries 646 `f64.const`,
from Porffor's precompiled builtins, and is invalid Wasm: `wasm-tools validate` answers
`func 6 failed to validate … type mismatch: expected f64, found i32 (at offset 0x3c6)`.

There are no WIT bindings for Porffor. Its exports take and return `(value, type)` pairs, so a
contract would need a hand-written adapter for every export, and the adapter's core module would
still sit in the same component as Porffor's floats.

### 4.2 Porffor today

The newest release, 0.0.0-alpha.27 (2026-11-28, commit `09fd45a`), lists only `porf c`, `porf native`
and running a script. Its README says "Porffor compiles JS to C (with an IR inbetween)", and its
renderer boxes every value as an `f64` (`porf_box_num`, `porf_bits_to_f64` in `compiler/render.js`).
Compiling that C to Wasm would carry the same floats. porffor.dev was not reachable from the cloud
container (it is outside the network allowlist); the README in the npm package and the repository
say the same.

### 4.3 ComponentizeJS 0.25.0

ComponentizeJS embeds the SpiderMonkey engine. For a one-function world
(`export increment: func(count: s64) -> s64`) with `disableFeatures: ['random', 'stdio', 'clocks',
'http', 'fetch-event']`, the component imports nothing, so rule 1 passes, but it is 11,286,995 bytes
with 13,469 `f64` and 565 `f32` instructions, and `admit` refuses it:
`floating-point support is disabled (at offset 0x94)`.

### 4.4 AssemblyScript, for comparison

[`js/assemblyscript-counter.ts`](427-go-js-contracts/js/assemblyscript-counter.ts) uses `i64` counts
and an explicit overflow abort. `asc counter.ts --runtime stub -O3 --noAssert` gives 239 bytes, no
float instruction, one import, `env.abort`; the `minimal` and `incremental` runtimes (linear-memory
GC) give 239 and 294 bytes, equally float-free. We did not build a contract component from it: it
has no maintained WIT bindings generator, and its strings are UTF-16, so its component would need
the canonical ABI's `string-encoding=utf16` option on every lift and lower. It is not JavaScript, and an
author would hit the same author-side gaps as in Go (section 7).

## 5. Size and fuel against Rust

Fuel is wasmtime's, summed over every store a command opened, on the same host and the same
interpreter. The Rust guest is the committed fixture, built by `just build-contracts` (release,
`overflow-checks` on, stripped). "Go z" is `-opt=z` and "Go 2" is `-opt=2`, both with the leaking GC;
"Go z, conservative GC" is `-opt=z -gc=conservative`, measured on the build before the `MapOrder`
probe choice was added.

| | Rust | Go z | Go 2 | Go z, conservative GC |
|---|---:|---:|---:|---:|
| Component size, bytes | 256,844 | 17,067 | 19,509 | 20,764 |
| Load: `module`, `version`, `schema` | 45,657 | 20,841 | 20,825 | 28,202 |
| create | 39,694 | 8,704 | 4,424 | 34,200 |
| create refused by the precondition | 9,938 | 2,288 | 1,191 | 8,534 |
| `Increment` | 96,787 | 20,204 | 10,506 | 80,629 |
| `IncrementOther` (nested) | 162,120 | 32,915 | 17,971 | 132,243 |
| `Increment` by bob (refused) | 31,667 | 7,904 | 3,922 | 30,365 |
| `Increment` at `i64::MAX` (trap) | 46,405 | 10,760 | 5,572 | 43,300 |

**Not a like-for-like comparison, and the reason matters.** The Go counter decodes a payload by
looking up the two fields it needs and ignores everything else. The Rust guest's generated code
decodes strictly: it checks the arena's shape, refuses an unknown or missing field and a wrong
kind, and builds `BTreeMap`s. Most of Rust's extra fuel is that strictness and the SDK's generality,
which a Go SDK that gave the same guarantees would pay too; we did not measure how much. What the
table does show is that a TinyGo contract is not expensive to run: every command costs less than
the Rust guest's, and the conservative GC costs about four times the leaking one here. Every figure is far inside
one call's budget of 100,000,000 (`FUEL_PER_CALL`). The Go `schema()` load spends about 20,000 fuel
decoding a hex string at run time; a byte literal would cost almost nothing.

The author's source is larger in Go: 194 non-blank, non-comment lines for `main.go` and `realloc.go`
(204 with the `MapOrder` probe), against 36 for the Rust counter's contract (its tests excluded), because the Rust macros generate
the dispatch, the encoding and the schema.

## 6. Determinism risks

| Risk | Go (TinyGo, `wasm-unknown`) | JavaScript | Excluded by the load check? |
|---|---|---|---|
| Clock | `time.Now()` answers the epoch, 0 s (`runtime_tinygowasm_unknown.go`). | Not measured: nothing loads. A clock would need an import. | Yes: no import but the ledger. A contract reads `ledger-time`. |
| Randomness | `hardwareRand` answers "none", so the runtime's PRNG starts from the constant seed 1. | Not measured. Porffor has a `--prng` option, so `Math.random` is an in-module PRNG. | Yes, the same rule; what is left is a constant. |
| Map iteration order | Go leaves it unspecified, and TinyGo randomizes it from that PRNG. Measured: the `MapOrder` probe ranged over a 12-key map and saw `cegikbdfhjla` in two separate commands, and the same at `-opt=z` and `-opt=2`. Scrambled but stable, because every call is a fresh instance from the same seed. A different TinyGo version may change it, but that is a different package. | Object key order is specified. | Not by the check, but deterministic per package. An SDK lint should still flag `range` over a map, because an author who expects sorted order gets a stable wrong order. |
| Floats | Absent once the four exports are stripped; the check proves it per build. | Inherent. | Yes, rule 2. |
| GC timing | The leaking GC never collects. The conservative GC collects inside the guest, in linear memory, under fuel, so its timing is a deterministic function of the allocations. | — | Yes, rule 5 keeps GC Wasm out; a linear-memory collector is ordinary guest code. |
| Out of memory | A growth past the store's 16 MiB limit traps the same way on every participant. Under the leaking GC every allocation of a call counts toward that limit, so a long Go body reaches it much sooner than a Rust one would; the conservative GC trades that for fuel (section 5). | Not measured: nothing loads. | Yes, the store limits. |
| Panics | A TinyGo panic writes its message through a `putchar` that does nothing, then traps with `unreachable`: deterministic, but the reason is lost. An SDK can `recover` in every export and call `ledger.Abort`. | — | Deterministic; the message is an SDK concern. |
| Schema against behaviour | **New.** The `MapOrder` choice is not in the `schema()` the component exports, yet the host dispatched it and ran its body. The host never reads the schema's choice list, consuming flags or argument types when it runs an exercise; it reads them only for upgrades. With `guest!` the schema and the dispatch come from one macro, so they agree by construction. In any other language they are two hand-kept copies. | Same. | **No.** It needs a new host guard (section 8). |

## 7. Author-side guarantees

The issue's second layer: what Rust and `altcanton-contract` give the author, and whether a Go or
JavaScript SDK could give it back.

| Guarantee | Go SDK | JavaScript | Cost in Go |
|---|---|---|---|
| Checked arithmetic (the overflow guarantee) | **Partly.** An `Int` type with `Add`, `Sub` and `Mul` methods that abort on overflow, as `altcanton-contract::Int` does. Go has no operator overloading, so `a + b` on a plain `int64` still wraps, and only a linter can forbid it. TinyGo's plain `int` is 32 bits on `wasm-unknown` (its `goarch` is `arm`), so it wraps at 2^31, not 2^63 as in big Go. | No: numbers are `f64`. | A type and a `go vet` analyzer. The analyzer is the part that makes it a guarantee. |
| Typed contract ids (`ContractId<T>`) | **Yes**, with generics: `ContractId[T]`. | No. | Small. |
| No `unsafe` (B7) | **Partly.** A check that refuses `import "unsafe"` and `//go:linkname` in the author's package, as `check-guests` refuses a root without `forbid(unsafe_code)`. The SDK itself needs `unsafe` for `cabi_realloc`. | — | Small, but the source bundle must carry it, so `verify` can run it. |
| Memory safety | **Yes**, Go is memory-safe without `unsafe`. | Yes. | — |
| Generated encoding, dispatch, party clauses and the implicit Archive (`guest!`, `#[derive(Payload)]`) | **Only by a code generator**, because Go has no macros. A `go generate` step reading struct tags (`altcanton:"signatory"`) could emit what `guest!` emits. | — | The largest piece: the prototype's 204 lines are what it would generate. |
| `schema()` from the types | **Only by the same generator**, writing `altcanton-schema-v2` bytes. A Go-side writer of `altcanton-model::canon` would have to agree byte for byte with Rust's, the way two view-hash implementations must. | — | Medium, and a second implementation of the byte convention to keep equal. |
| Exhaustive matching | **No.** Go has no sum types; a missing `case` compiles. | No. | Not recoverable. |
| `MockLedger` and its parity test | **Yes**, as a Go package, with its own copy of the interpreter's rules, and a parity test like `mock_parity.rs`. | — | Medium, and a third copy of the rules. |

So a Go SDK can rebuild most of the Rust surface, at the price of a code generator, a linter, a
second writer of the schema bytes, and no exhaustiveness. JavaScript cannot rebuild checked integer
arithmetic at all.

## 8. A guard the host needs before any second language

The host should check every create and exercise against the package's own schema: refuse a
template or a choice the schema does not declare, check that `consuming()` agrees with the schema's consuming flag, and type-check the
choice argument and result values against the declared types. Today `guest!` makes these agree, so
the gap cannot be reached from Rust built with our SDK; a hand-written Rust component could reach it
too, but the load check does not stop one, and a second language makes the hand-written path the
normal one. Canton does not separate the two: a Daml-LF package is both the code and its type
description, so there is no second copy to disagree (we did not read Canton's engine for this). We propose filing this as its own issue, blocking any build of
section 9.

## 9. Feature-flag sketch, for Go

**Canton's precedent.** Canton has one contract language, so it has no language switch. The
nearest thing is a per-participant switch, off by default, for the non-stable protocol and LF
versions: `ParticipantNodeParameterConfig.devVersionSupport`, which "will turn on Daml LF dev
version"
(`community/participant/src/main/scala/com/digitalasset/canton/participant/config/ParticipantNodeConfig.scala`,
`ParticipantNodeParameterConfig`, read 2026-12-11 at `3694e3f`). We borrow its shape, an opt-in per
participant that defaults to off; how Canton's engine applies it to a package we did not read, so
the steps below are our own.

1. **The language is the bundle's recipe, and the vetting names it.** `altcanton-bundle` already
   names its recipe, `RECIPE = "altcanton-wasm-1"`, in the bundle's manifest, and the `SourceId` a
   vetting carries commits to the bundle. A Go bundle names `altcanton-tinygo-1`: the TinyGo image
   by digest, `wit-bindgen-go`, the float-export step with its pinned flags, and wasm-tools. Because
   a participant that receives a vetting does not hold the bundle, `VettedPackage` gains a `recipe`
   field, under the topology key's and the participant's signatures, so every participant can see
   the language without the bundle. It needs an encoding under which every existing vetting's
   signed bytes stay as they are, as #332 U1 did when it added the version under a new tag, `0x0A`
   (`altcanton-validation/src/topology.rs`): a vetting without a recipe keeps its old form and reads
   as `altcanton-wasm-1`. This is a change to the topology's wire and on-disk format.
2. **A participant opts in.** A new participant setting, `--contract-recipe altcanton-tinygo-1`
   (repeatable; `altcanton-wasm-1` is always on), says which recipes it will run. `just topology … add
   vet` refuses to order a vetting whose recipe the local participant has not enabled, and
   `ComponentRegistry::new` refuses to load a component configured with such a recipe. The registry
   sees only bytes today, so `--component` would carry the recipe, read from the bundle the
   component was vetted with.
3. **A confirmer refuses what it has not opted in to.** A view that runs a package whose vetting
   names a recipe the confirming participant has not enabled is rejected, as `unvetted_package` is
   today; the submitter checks the same before ordering, as it does for vettings. That keeps a
   participant that never enabled Go from being asked to confirm Go code.
4. **`altcanton-bundle verify` learns the recipe.** Today `build_files` runs cargo; for
   `altcanton-tinygo-1` it runs the pinned TinyGo image and the post-processing step, and the same
   byte-for-byte comparison decides. Section 3.5 shows the build reproduces. `verify` needs Docker,
   or a pinned TinyGo release, which the cloud container cannot download from GitHub releases
   today (section 10).
5. **Admission stays the same.** The load check is language-blind, which is the point: a Go
   component passes or fails it exactly as a Rust one does.

**What the flag protects, and what it does not.** The `recipe` is a claim by the vetting
participant, signed but unchecked by a confirmer, who holds no bundle; only the vetting side
rebuilds. A dishonest vetter could label a Go build `altcanton-wasm-1`. That does not weaken the
ledger's safety, because admission and the interpreter treat every component the same whatever it
claims. The flag only records what an honest participant agreed to run, as a vetting records which
builds it agreed to run.

Nothing here touches the ledger model. Steps 1 and 3 are a wire change and a confirmation check, so
a build would be high-risk under CLAUDE.md's review rule.

## 10. Canton and limits

- **Canton's approach** is one contract language, Daml-LF, with a per-participant switch for LF
  versions that are not yet stable (section 9). The Polyglot Canton white paper's §4 is the
  precedent for Wasm contracts beside Daml, in Rust and AssemblyScript
  ([our comparison](2026-07-11-wasm-boundary-vs-polyglot-canton.md)); it, too, puts the language
  boundary at the host functions. A second language here is a departure from Canton's practice in
  the same direction the white paper points.
- **The equivalence problem stays open.** [Motivation](../book/src/motivation.md) says a hash names
  one build of one implementation and says nothing about whether two implementations behave the
  same. A Go counter and a Rust counter are two packages with two ids; nothing proves they agree.
  This report shows they agree on seven commands, not in general.
- **Not measured:** a Go SDK (none exists), the strict decoder's share of Rust's fuel, wall-clock
  time, interface exports in Go, a build on macOS (the build ran in a Linux container only), and
  AssemblyScript beyond a core module.
- **Environment.** Docker Hub rate-limited the first image pull (`429 Too Many Requests`); a retry by
  version tag succeeded. TinyGo's and wasm-tools' GitHub release downloads are not
  reachable from the cloud container, so TinyGo came from Docker Hub and wasm-tools from crates.io.
  porffor.dev is outside the network allowlist.
- **The book's text.** [Motivation](../book/src/motivation.md#contracts-in-webassembly) says Go is
  ruled out because TinyGo's runtime imports WASI. That holds for TinyGo's WASI target, not for
  `wasm-unknown`. The same paragraph says ComponentizeJS's runtime imports WASI; with its features
  disabled it imports nothing, and floats are what rule it out (section 4.3). If György accepts section 1, that paragraph changes with the build, as #375
  anticipated.

## 11. Questions for György

1. **Go as a second language:** build it, behind the flag of section 9, or record the result and
   stop here? We recommend recording it now and building only if a user asks for Go, because the
   SDK (section 7) is several shifts of work and the equivalence problem (section 10) stays.
2. **The schema guard (section 8):** file it as its own issue now, independent of Go? We recommend
   yes: it closes a gap a hand-built Rust component can reach today.
3. **JavaScript:** confirm no-go, rather than relaxing the no-float rule for it?
4. **AssemblyScript:** leave it as a note, or open a research issue like this one?

**Decisions (György, 2026-12-11):**

1. Go is recorded, not built. A build waits for a user who asks for Go.
2. The schema guard is filed as [#455](https://github.com/gyorgybalazsi/alt-canton/issues/455),
   at medium priority.
3. JavaScript is a no-go. The no-float rule stays.
4. AssemblyScript stays a note in this report. No research issue is opened.

## 12. Reproducing

- **Go:** copy `docs/design/427-go-js-contracts/go-counter/` to a scratch folder beside a copy of
  `crates/altcanton-execution/wit/` at the same relative path, or run it in place and delete the
  generated `gen/`, `vendor/`, `wit/` and `out/` afterwards, then run `build.sh [z|2]` (needs
  Docker, Go, wasm-tools 1.264.0 and npm). It prints the component's SHA-256: `11a6debb…` at `z`, `3b1e866b…` at
  `2`.
- **Probe:** apply [`probe/instrumentation.patch`](427-go-js-contracts/probe/instrumentation.patch),
  copy [`probe/zz_lang_probe.rs`](427-go-js-contracts/probe/zz_lang_probe.rs) into
  `crates/altcanton-execution/tests/`, and run
  `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 PROBE_TRACE=1 PROBE_MAP=1 PROBE_WASM=<absolute path to the component> cargo test -p altcanton-execution --test zz_lang_probe -- --nocapture`.
  The path must be absolute, because the test runs in the crate's folder.
- **Porffor:** `npm i porffor@0.61.13`, then `porf wasm -O1 --module counter.js counter.wasm`, and
  `--valtype=i32` for the i32 runs. Wrap a core module for the check with an empty world:
  `mkdir -p w && printf 'package probe:empty;\nworld empty {}\n' > w/w.wit`,
  `wasm-tools component embed w --world empty counter.wasm -o e.wasm`,
  `wasm-tools component new e.wasm -o counter.component.wasm`.
- **ComponentizeJS:** `npm i @bytecodealliance/componentize-js@0.25.0`, then
  `node componentize-build.mjs` in [`js/`](427-go-js-contracts/js/), with the one-function world in
  `wit/w.wit`.
- **AssemblyScript:** `npm i assemblyscript@0.28.21`, then
  `npx asc assemblyscript-counter.ts --runtime stub -O3 --noAssert -o counter.wasm`.

# #300 — SurrealDB functions as a contract language

**Issue:** [#300](https://github.com/gyorgybalazsi/alt-canton/issues/300), could SurrealDB's custom
functions and authorization serve as a quasi smart-contract language instead of today's
WebAssembly one?

**Status:** investigation report, 2026-12-06 (day shift). No code changes. The recommendation in
section 1 and the questions in section 10 wait for György. Section numbers here are this
report's own: a bare section sign in this repository names the 3d design spec.

**Sources.** SurrealDB's documentation for 4.x, read on 2026-12-06: `DEFINE FUNCTION`,
`DEFINE EXTENSION` (Surrealism), capabilities, environment variables, `BEGIN`, `SELECT`,
numbers, and the RPC protocol (links in section 11). **Probes** ran against the `surreal` 4.0.1
linux-amd64 release binary, the version CI uses, with the in-memory engine over HTTP `/sql`. The
probe scripts are in the project's files under `wip/300-surrealdb-probes/`. Canton was read at
`3694e3f`, the commit the router and reassignment designs read. The repository was read at
`3c1f196` (main).

---

## 1. Recommendation

**Do not use SurrealDB as a write-side contract language, neither as a replacement nor as a second
language. Use it for read-side logic only, as an optional, small follow-up.**

A contract language here has one job that matters most: every confirming participant runs a view
again, from the inputs the view carries, before anything is written, and must reach the same
transaction tree. SurrealQL functions are built for the opposite: they run inside the store, read
and write its records directly, and leave no tree behind. Each requirement in section 2 can be bent into
shape (a scratch database per view, a server with functions denied, a static checker over the
function bodies, the server version folded into the package id), but each bend rebuilds by hand
something the Wasmtime host already guarantees, and five of the six stay weaker than today's
(section 6). Only isolation (W6) can match.
Measured, the SurrealQL version of the ticket purchase is also no faster once the round trips a
confirmer needs are counted (section 5).

The read side is different. A participant's projection already lives in SurrealDB, nobody else
has to agree with a read, and Canton's own answer for reads is a set of SQL functions over a
participant's store (the Participant Query Store, section 8). A few `DEFINE FUNCTION`s that alt-canton
ships with its schema, such as `fn::acs::active`, fit that precedent and could serve #260's
read API.

**SurrealDB's Wasm extensions (Surrealism) do not change the answer.** They are our current
design, Rust compiled to Wasm, moved inside the database, with weaker guarantees: experimental,
WASI Preview 2, a wall-clock timeout instead of fuel, and a store transaction instead of a pure
interpreter (section 3.3).

## 2. What a write-side contract language must do here

These come from the issue, from the coordinator's brief and from Canton's model conformance check.

| | Requirement | Where it holds today |
|---|---|---|
| W1 | **Runs from the view's inputs, before anything is written.** Canton re-interprets a view against the contracts the view carries, not against the local store: `ModelConformanceChecker.reInterpret` builds a `ReplayContractLookup` from `view.inputContracts` (`community/participant/.../protocol/validation/ModelConformanceChecker.scala:306-345`). A participant's store holds only its own projection, so it may not hold the inputs at all. | `Interpreter` runs on the view's `inputs_deep`; the store is written only after the verdict. |
| W2 | **Deterministic across confirmers.** Same command, inputs, ledger time, seed and package give the same tree on every machine. | Admission refuses WASI, floats, SIMD and threads. A guest has no clock; it reads the ledger time through the `ledger-time` imports. |
| W3 | **The host builds the action tree.** Every create, exercise, fetch and archive is a host call, so the host records it, checks its authorization as it goes, and decomposes the tree into views. The contract cannot write state any other way. | The only imports that touch the ledger are `create`, `fetch` and `exercise`; `archive` is an exercise of the implicit Archive choice. |
| W4 | **Deterministic bounds.** A body over budget is over budget on every confirmer. | Fuel, node and memory budgets per transaction (`altcanton-execution::limits`); the wall-clock deadline is only a backstop. |
| W5 | **Code identity.** A package is hashable, vettable per domain, rebuildable from source (O2) and later upgradable (#270). | SHA-256 of the component bytes; `VettedPackage` names it and its source bundle. |
| W6 | **Isolation.** A body touches only its inputs and what it creates. | A guest has no store access at all. |

## 3. What SurrealDB offers

### 3.1 `DEFINE FUNCTION`

```surql
DEFINE FUNCTION [ OVERWRITE | IF NOT EXISTS ] fn::@name ( [ @argument: @type ... ] ) [ -> @type ] {
    [ @query ... ]
    [ RETURN @returned ]
} [ COMMENT @string ] [ PERMISSIONS [ NONE | FULL | WHERE @condition ] ]
```

A function is stored in the database, may call itself and other functions, and **reads and writes
records** with ordinary statements. Its body runs as one transaction and rolls back on `THROW`. It
runs **with the caller's permissions**: `PERMISSIONS` only says who may call it. Since 4.0, a
function called from a `VALUE`, `ASSERT`, `DEFAULT`, `COMPUTED` or `PERMISSIONS` clause must not
write. Defining one needs an owner or editor.

### 3.2 Permissions, access, events, scripting

Table and field `PERMISSIONS` and `DEFINE ACCESS ... TYPE RECORD` decide which **database user**
may read or write which record. `DEFINE EVENT` runs statements after a write. Embedded JavaScript
functions exist behind `--allow-scripting`, with their own stack, memory and time limits.

### 3.3 Surrealism extensions

`DEFINE EXTENSION ext::name FROM <bucket file | silo package> [DIGEST ...] [SIGNER ... | UNSIGNED]
[CAPABILITIES {...}]` loads a `.surli` archive: Rust marked `#[surrealism]`, built with
`surreal ext build` for `wasm32-wasip2`. Each call runs on a fresh instance. It reads and writes
through **the calling query's transaction**. The digest is the SHA-256 of the archive's `MANIFEST`,
which lists each file's SHA-256. Capabilities grant network, SurrealQL functions, queries,
scripting and writes, and lower the memory and **time** limits per call. The documentation
mentions no fuel, does not say which WASI imports (clocks, random) an extension gets, and calls
the feature **experimental**; it needs `--allow-experimental surrealism`.

### 3.4 Transactions and capabilities

`BEGIN ... CANCEL` rolls back every write, but **a cancelled script returns no results either**
(probe P4). Since 3.0 the WebSocket RPC has `begin`, `commit` and `cancel`, so a client can run
queries inside a transaction, read their results, and then cancel. **We took the RPC path from the documentation and did not run it**: it is WebSocket only, and
every probe here used HTTP `/sql`. `--deny-funcs` refuses named
functions or whole families server-wide, at call time, not at definition time (probe P6).

## 4. The ticket model both ways

The model is #265's, built in PR #282 (`example-contracts/ticket-lib`): `Cash` (signatory issuer, observer
owner) with a consuming `Transfer`, `TicketOffer` (signatory organizer, observer buyer) with a
consuming `Accept` that fetches the cash, checks its amount, transfers it and creates a
`TicketAgreement` signed by both.

### 4.1 Rust, as it stands

```rust
#[template(signatory(issuer), observer(owner))]
pub struct Cash { pub issuer: Party, pub owner: Party, pub amount: Decimal }

#[choice(controller(owner))]
impl Choice for Transfer {
    fn exercise(self, l: &dyn Ledger, c: Cash) -> Update<ContractId<Cash>> {
        l.create(&Cash { owner: self.new_owner, ..c })
    }
}

#[choice(controller(buyer))]
impl Choice for Accept {
    fn exercise(self, l: &dyn Ledger, o: TicketOffer) -> Update<ContractId<TicketAgreement>> {
        let cash = l.fetch(&self.cash_id)?;
        ensure!(cash.amount == o.price, "the cash holds {}, but the ticket costs {}", cash.amount, o.price);
        l.exercise(&self.cash_id, Transfer { new_owner: o.organizer.clone() })?;
        l.create(&TicketAgreement { organizer: o.organizer, owner: o.buyer })
    }
}
```

Signatories, observers, controllers, the one-level authorization rule, the consuming archive and
the tree are the host's and the macros' business. The author writes only the body.

### 4.2 SurrealQL, as a sketch that runs

Nothing in SurrealDB knows what a signatory or a consuming choice is, so the sketch defines
**ledger primitives** first and every template function goes through them. `$ctx` is the
authorizing context, the parties whose authority the body runs with.

```surql
-- In a database that exists (DEFINE DATABASE first, on a fresh server).
DEFINE TABLE contract SCHEMAFULL;
DEFINE FIELD template ON contract TYPE string;
DEFINE FIELD args ON contract TYPE object FLEXIBLE;
DEFINE FIELD signatories ON contract TYPE array<string>;
DEFINE FIELD observers ON contract TYPE array<string>;
DEFINE FIELD active ON contract TYPE bool DEFAULT true;
DEFINE TABLE node SCHEMALESS;

-- create: every signatory must be in the authorizing context.
DEFINE FUNCTION fn::ledger::create($ctx: array<string>, $id: string, $template: string,
    $args: object, $sigs: array<string>, $obs: array<string>) -> record<contract> {
  IF array::len($sigs) == 0 { THROW "no signatory" };
  IF array::len(array::complement($sigs, $ctx)) > 0 { THROW "create of " + $template + " lacks authorization" };
  LET $c = CREATE ONLY type::record("contract", $id)
    CONTENT { template: $template, args: $args, signatories: $sigs, observers: $obs } RETURN id;
  CREATE node CONTENT { kind: "create", contract: $c.id, template: $template };
  RETURN $c.id;
};
-- fetch: the authorizers must share a stakeholder with the contract (#246's rule).
DEFINE FUNCTION fn::ledger::fetch($ctx: array<string>, $cid: record<contract>, $template: string) -> object {
  LET $c = SELECT * FROM ONLY $cid;
  IF $c == NONE OR !$c.active { THROW "fetch of an inactive contract" };
  IF $c.template != $template { THROW "wrong template" };
  IF array::len(array::intersect($ctx, array::union($c.signatories, $c.observers))) == 0 { THROW "fetch not authorized" };
  CREATE node CONTENT { kind: "fetch", contract: $cid };
  RETURN $c.args;
};

DEFINE FUNCTION fn::cash::create($ctx: array<string>, $id: string,
    $a: { issuer: string, owner: string, amount: decimal }) -> record<contract> {
  RETURN fn::ledger::create($ctx, $id, "Cash", $a, [$a.issuer], [$a.owner]);
};
DEFINE FUNCTION fn::cash::transfer($ctx: array<string>, $cid: record<contract>,
    $new_owner: string, $new_id: string) -> record<contract> {
  LET $c = SELECT * FROM ONLY $cid;
  IF $c == NONE OR !$c.active OR $c.template != "Cash" { THROW "Transfer on an inactive or foreign contract" };
  IF $c.args.owner NOTINSIDE $ctx { THROW "Transfer needs the owner" };
  UPDATE $cid SET active = false;
  CREATE node CONTENT { kind: "exercise", contract: $cid, choice: "Transfer", consuming: true };
  -- one-level rule: the body runs with the signatories' and the controller's authority only
  LET $body = array::union($c.signatories, [$c.args.owner]);
  RETURN fn::cash::create($body, $new_id, { issuer: $c.args.issuer, owner: $new_owner, amount: $c.args.amount });
};

DEFINE FUNCTION fn::offer::create($ctx: array<string>, $id: string,
    $a: { organizer: string, buyer: string, price: decimal }) -> record<contract> {
  RETURN fn::ledger::create($ctx, $id, "TicketOffer", $a, [$a.organizer], [$a.buyer]);
};
DEFINE FUNCTION fn::offer::accept($ctx: array<string>, $oid: record<contract>,
    $cash_id: record<contract>, $ids: array<string>) -> record<contract> {
  LET $o = SELECT * FROM ONLY $oid;
  IF $o == NONE OR !$o.active OR $o.template != "TicketOffer" { THROW "Accept on an inactive or foreign contract" };
  IF $o.args.buyer NOTINSIDE $ctx { THROW "Accept needs the buyer" };
  UPDATE $oid SET active = false;
  CREATE node CONTENT { kind: "exercise", contract: $oid, choice: "Accept", consuming: true };
  LET $body = array::union($o.signatories, [$o.args.buyer]);
  LET $cash = fn::ledger::fetch($body, $cash_id, "Cash");
  IF $cash.amount != $o.args.price {
    THROW "the cash holds " + <string>$cash.amount + ", but the ticket costs " + <string>$o.args.price };
  fn::cash::transfer($body, $cash_id, $o.args.organizer, $ids[0]);
  RETURN fn::ledger::create($body, $ids[1], "TicketAgreement",
    { organizer: $o.args.organizer, owner: $o.args.buyer }, [$o.args.organizer, $o.args.buyer], []);
};
```

It runs. One purchase archives the offer and alice's cash, creates the organizer's cash and the
agreement. Cash of 9 is refused, the organizer cannot accept, and alice cannot issue cash the bank
signs. What the sketch shows:

- **The author writes the ledger rules, not only the body.** Each choice repeats the active check,
  the template check, the controller check, the archive, the node record and the one-level
  context. The Rust macros generate all of it once. A template function that forgets one is still
  a valid function.
- **Nothing forces a write through the primitives.** A function that runs
  `UPDATE contract:p0 SET args.owner = "mallory"` succeeds and records no node (probe P8). W3 and
  W6 would need a static checker over each function body, written against SurrealDB's parser,
  that allows only calls to `fn::ledger::*` and refuses `CREATE`, `UPDATE`, `DELETE`, `RELATE`
  and `INSERT` everywhere else.
- **The caller must supply every new contract's id** (`$id`, `$ids`), because a `CREATE` without
  one draws a random id (P2). Today the host derives an authenticated id from the seed; SurrealQL
  has `crypto::sha256`, but not `canon.rs`'s byte convention.
- **The tree comes back unordered.** The `node` rows read back in random-id order, not in
  execution order (P4), so the primitives would also need a sequence counter and a parent pointer
  to rebuild the tree.
- **Types coerce rather than refuse.** `amount: decimal` turned the float `1.5` into a decimal
  without complaint (P3), and the decimal prints without the fixed scale `Numeric<10>` keeps: the
  error says "the cash holds 9" where Rust says "9.0000000000". Signatories, observers and
  controllers are strings and arrays, checked only when a function runs.

## 5. Measured

All on `surreal` 4.0.1, in memory, on this cloud container.

| | Probe | Result |
|---|---|---|
| P1 | `9223372036854775807 + 1`, `* 2` | **Error**, "Cannot perform addition". Plain `int` arithmetic is checked. `1 / 3` is `0`. |
| P2 | `time::now()`, `rand::int`, `rand::uuid::v7`, `CREATE probe` without an id | All differ between runs. The random record id is not a function and no capability refuses it. |
| P3 | `1.5 + 0.1`; a float passed to a `decimal` parameter | `1.6f`, a float by default; the parameter coerces it to `1.5dec`. |
| P4 | `BEGIN; LET $r = fn::offer::accept(...); SELECT ... FROM node; CANCEL;` in one request | Writes rolled back, **and every statement's result discarded**. A `THROW` of the tree, instead of `CANCEL`, does return it, as an error string. |
| P5 | `INFO FOR DB` | Returns each function's definition as text the server normalizes (keys sorted, quotes rewritten). |
| P6 | Server started with `--deny-funcs "rand,time::now,http,sleep"` | Calls refused at run time. Defining a function that calls `rand::int` succeeds; calling it fails. `session::id()` and `$session` still answer, and `CREATE` still draws a random id. |
| P7 | 1,000 `Accept`s in one request, after 1,000 cash and offer creates | 298 ms, so **about 0.3 ms per purchase** inside the server. |
| P8 | A function that `UPDATE`s a contract directly | Succeeds, owner changed, no node recorded. |
| P9 | `fn::acs::active` and the ticket query as functions over alt-canton's store shapes (section 8), on a few hand-written records | Both answer as expected. The field and edge names match `schema.rs` and the query `demo_tickets.rs` runs; no demo-written store was used. |

P7 against today's path: #283 measured check 3 at about 0.5 ms per view in Wasm. The SurrealQL
number excludes what a confirmer would add for W1: creating or clearing a scratch database,
writing the view's inputs into it, a round trip per view and reading the tree back. #283's own
`seed` column prices the second of those: writing inputs as root creates cost about 5.4 ms per
input (1,821 ms for 334). The probe's writes are also not representative of the real store: an
`Accept` there makes about eight small writes in 0.3 ms, while #283 measured `apply` at about
7 ms per node, spent inside the server, most likely on the real schema's unique edge indexes,
projection and party upserts. **No performance case either way.**

## 6. Each requirement, judged

| | SurrealQL functions | Surrealism extension | Rust + Wasm today |
|---|---|---|---|
| W1 inputs, before writing | Needs a scratch database per view (or per request), seeded with the view's inputs, run in an RPC transaction, read, then cancelled. Its schema and every package's functions must be installed there first. Seeding the participant's own database instead fails twice: it may already hold a record under an input's id (a contract it saw archived later, say), and nothing stops a function from reading records that are not inputs (P8). | Same, since an extension runs in the calling query's transaction. | Pure interpreter over `inputs_deep`. |
| W2 determinism | Server-wide `--deny-funcs` for `rand`, `time`, `http`, `sleep`, `session::*` and more, though `$session` is a parameter that no capability closes (P6), plus a static check that every `CREATE` names an id and every `SELECT` that feeds a result has `ORDER BY` (the order without it is undefined). Floats remain available. | WASI P2 imports are not documented; we could not check whether clocks and randomness reach a guest. | Admission refuses at load. |
| W3 host-built tree | By convention only, unless a static checker restricts bodies to `fn::ledger::*` (P8). | The extension calls the store itself; the same problem. | Structural. |
| W4 deterministic bounds | `TIMEOUT` and the per-call extension timeout are wall-clock, so two confirmers can disagree on a body near the limit. `SURREAL_MAX_COMPUTATION_DEPTH` (120) is deterministic but bounds depth only. Memory limits are per query, in bytes the engine version decides. **No fuel.** | Wall-clock timeout and memory per call; no fuel documented. | Fuel per transaction; deadline only a backstop. |
| W5 identity | Hash the normalized definitions from `INFO FOR DB`. The text's form and the functions' meaning both belong to the server version (4.0 alone changed `RETURN` inside transactions and side effects in clauses), so the package id would have to include the SurrealDB version, and every confirmer of a domain would have to run the same release. Canton pins semantics differently: a Daml-LF package records the LF version it targets. | `DIGEST` is a SHA-256 over a manifest; reproducibility of `surreal ext build` is unmeasured. | Byte-identical rebuild from a source bundle (O2), checked in CI. |
| W6 isolation | Possible: call contract functions as a record user whose table permissions reach only the scratch tables. | Capabilities default to nothing. | No store access. |

## 7. Permissions are not Canton authorization

SurrealDB's permissions answer **which authenticated database user may read or write this
record, now, on this server**. Canton's authorization answers **which parties' authority this
action carries, in this transaction, on every participant**: the submitters for a root action,
and the target's signatories and the actors for its consequences. The first is evaluated against
a session; the second is a property of the tree that every confirmer recomputes, and it changes as
the tree descends. In the sketch the parties are data (`$ctx`), not users, and the functions check
them by hand. Permissions would still help as **isolation** (W6): a record user limited to the
scratch tables cannot reach the participant's own `transaction`, `created` or `counter` records.

## 8. The read side

Reads need none of W1 to W5: a read runs on one participant, over its own projection, and nobody
has to agree with it. **Canton's precedent is the Participant Query Store (PQS)**, a sidecar that
writes a participant's events into PostgreSQL and serves them through SQL functions such as
`active(template, [offset])`, `creates`, `archives`, `exercises` and `lookup_contract`. No Daml
runs on the read path.

alt-canton's projection is already in SurrealDB, in the shapes the explorer reads, so the same
idea needs only a few functions installed with the schema. Both of these ran against those shapes
(P9):

```surql
DEFINE FUNCTION fn::acs::active($template: string) {
  RETURN SELECT * FROM created WHERE template_name = $template AND array::len(<-consumes) = 0;
};
DEFINE FUNCTION fn::ticket::purchases() {
  RETURN SELECT
    offset,
    array::first(->consequence->created[WHERE template_name = 'TicketAgreement'].create_arguments.owner) AS buyer,
    array::first(->target->created.create_arguments.price) AS price
  FROM exercised WHERE choice_name = 'Accept' ORDER BY offset;
};
```

The example ignores reassignment: a contract with an `unassigns` edge and no later `assigns` is not
active on its domain, and the example still lists it. A real version would be per domain (offsets
compare only within one), would exclude contracts in transit, would read at an offset as PQS
does, and run as a read-only database user. That makes it a natural half of #260's read API, and
SurrealDB Explorer and canton-event-graph-syncer could share it, as long as the shapes stay
compatible. Package-specific queries such as `fn::ticket::purchases` are examples, not part of a
package's identity, because nothing is vetted on the read side.

## 9. The four options

- **Replace the Wasm language.** No. It weakens W1 to W5 as they hold today and buys
  nothing measurable. It would also tie the ledger's meaning to one database release.
- **Add a second language.** No. Every requirement in section 2 would need its own machinery for
  SurrealQL beside the Wasm host's: the scratch databases, the static checker, the version pin,
  a second vetting path. Canton's own polyglot work keeps one engine and adds Wasm as a target
  under it (`docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`).
- **Reads only.** Yes, as a small follow-up: alt-canton ships a fixed set of read functions with
  its schema, PQS-style, and #260 serves them or something built on them.
- **Drop entirely.** The fallback if the read functions are not wanted. Nothing in the write path
  depends on this report.

## 10. Questions for György

- **Q1.** Accept the recommendation: no SurrealDB write-side language, read functions only?
  *Recommended: yes.*
- **Q2.** If yes, where do the read functions go: into #260 as the store-side half of the read
  API, or into a new issue of their own? *Recommended: a new issue of its own, related to #260
  but not blocking it, because the functions are useful to the explorer before any gRPC read API
  exists, and #260 can serve them or build its own reads.*
- **Q3.** Should Surrealism extensions be revisited once they leave experimental status? *Not
  recommended: they would still run inside a store transaction (W1, W3), so their status is not
  what rules them out.*

## 11. References

- SurrealDB: [DEFINE FUNCTION](https://surrealdb.com/docs/surrealql/statements/define/function),
  [DEFINE EXTENSION](https://surrealdb.com/docs/surrealql/statements/define/module),
  [extension architecture](https://surrealdb.com/docs/learn/extensions/guides/module-architecture),
  [capabilities](https://surrealdb.com/docs/surrealdb/security/capabilities),
  [environment variables](https://surrealdb.com/docs/surrealdb/cli/env),
  [BEGIN](https://surrealdb.com/docs/surrealql/statements/begin),
  [SELECT](https://surrealdb.com/docs/surrealql/statements/select),
  [numbers](https://surrealdb.com/docs/surrealql/datamodel/numbers),
  [RPC](https://surrealdb.com/docs/surrealdb/integration/rpc).
- Canton: `ModelConformanceChecker.reInterpret` at `3694e3f`,
  [PQS SQL reference](https://docs.canton.network/appdev/reference/pqs-sql-reference.md).
- This repository: `example-contracts/ticket-lib` (#282),
  `docs/reports/2026-12-05-scale-bottlenecks.md` (#283), `altcanton-execution::limits`.

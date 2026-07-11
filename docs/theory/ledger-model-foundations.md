# Ledger-Model Foundations (living notes)

**Status:** living document — extend as layers are built (Layer 2 WASM/conformance, Layer 3 sync).
**Scope:** the theory alt-canton relies on, in our own words, grounded in the Daml/Canton ledger-model docs. Two topics so far: (1) why per-party projection consistency implies whole-ledger consistency; (2) why causality can be tracked structurally (a materialized DAG) instead of with vector clocks.

Sources: Daml "Causality and Local Ledgers" ([local-ledger](https://docs.daml.com/1.18.1/concepts/local-ledger.html)); "Integrity" ([ledger-integrity](https://docs.daml.com/concepts/ledger-model/ledger-integrity.html)); the Daml language paper ([arXiv:2303.03749](https://arxiv.org/pdf/2303.03749)). The theorem *statement* and *proof framing* below are our synthesis — the docs define the pieces and state the causality-graph↔ledger equivalence but do not spell out the local⇒global proof.

---

## 1. Per-party projection consistency ⇒ whole-ledger consistency

### Setup (from the docs)

- A ledger is a **causality graph**: a transitively-closed DAG of actions; its **action order** is the induced partial order.
- **Consistency** is defined **per contract** (and per key): among the actions on a contract `c`, the `Create` precedes all others, a consuming `Exercise` is last and unique, nothing follows a consuming exercise, etc. The global predicate is the conjunction over all contracts.
- **Projection / P-reduction** `projP(G)`: keep the vertices `P` is a **stakeholder informee** of, with the induced edges (order-preserving on the kept actions).
- **P-consistency:** `G` is consistent for party `P` iff `G` is consistent on all actions `P` is a stakeholder informee of.
- **Stakeholder informee:** `P` is an informee of the action **and** a stakeholder of the affected contract.
- Stated in the docs: `G` is consistent **iff** its topological sort is a ledger-consistent sequence (causality-graph ↔ sequence equivalence).

### Theorem

> `G` is consistent **iff** it is P-consistent for every party `P`.

The direction that matters operationally is **⇐**: if every party's local projection is consistent, the whole virtual ledger is consistent.

### Proof (covering argument)

Three facts:

1. **Consistency decomposes per contract.** The global predicate is `⋀_c (predicate on the actions of c)`; no clause mentions two contracts at once.
2. **Stakeholder-completeness.** By the model's informee rules, a contract's **signatories are stakeholder-informees of *every* action on it** (create/exercise/fetch), and every contract has ≥1 signatory. So for a signatory `s` of `c`, `{actions on c} ⊆ {actions s is a stakeholder-informee of}`.
3. **Projection preserves order.** `projP` keeps induced edges, so the relative causal order among retained actions is unchanged.

⇐: pick any contract `c` and a signatory `s`. By (2)+(3), all of `c`'s actions appear in `s`'s stakeholder-informee set with the same order as in `G`. `s`-consistency ⇒ `G` is consistent on those actions ⇒ the per-contract predicate for `c` holds in `G`. `c` arbitrary ⇒ by (1), `G` is globally consistent. (⇒ is immediate: a restriction of a consistent order is consistent.) ∎

### Reading

Not a named graph-theory theorem — a **local-to-global / covering (sheaf-flavored)** argument: the per-party stakeholder-informee sets **cover** all actions, **each contract's action-set lies entirely inside one cover member** (a signatory's view), and projection is order-preserving, so every per-contract obligation is *reflected* by a single party's projection with no cross-party stitching.

**The load-bearing hinge is fact (2), stakeholder-completeness — a design invariant of the privacy/informee rules, not a theorem.** Drop it (let a contract's actions be split across parties none of whom sees them all) and per-party consistency would **not** imply global consistency. The depth is in the disclosure model guaranteeing that invariant, not in the combinatorics.

---

## 2. Structural causality vs. vector clocks

**Canton uses privacy-aware vector clocks** to track causality because its participants each hold only a **partial** view (their parties' local ledgers) and there is **no single node holding the global causality graph** (privacy forbids it) and **no global total order** across synchronizers. A per-party clock is a compact summary of "what causal history must precede this event," letting independent participants order the same party's stream consistently, preserve causality across synchronizer reassignment, and detect violations — all without materializing or sharing the global graph.

**alt-canton Layer 1 does not need them.** It **materializes the full causal DAG in Neo4j**, so causality is answered by **reachability queries** (Cypher), and the per-contract consistency checks are direct graph lookups. Vector clocks are a substitute for *not having* the graph on hand; we have it. This is a concrete payoff of the graph-native bet, and it is why `offset` is only an identifier (not the ordering authority).

**They may reappear at Layer 3.** Once the ledger is genuinely multi-participant with *partial* per-node views coordinating across synchronizers, we hit Canton's exact problem and vector clocks (or an equivalent compact causal summary) become the natural mechanism — *unless* alt-canton keeps a single authoritative shared graph. That is an open Layer-3 architecture decision.

**Link to §1.** The projection theorem is what makes a partial-view design sound: if each participant validates its local projection and the stakeholder-completeness invariant is preserved across synchronizers, local consistency composes into a consistent virtual ledger. Vector clocks would be the *ordering* mechanism under that model; the theorem is the *correctness* guarantee.

---

## 3. How this maps to the code

- **Layer 1 (implemented).** Full causal DAG materialized; global consistency checked directly (no projections needed for validation, no vector clocks). Projection is computed for disclosure only (§7.3 of the Layer 1 spec), not as a validity gate.
- **Layer 3 (future).** If partial per-participant views are adopted, the §1 theorem + a causal-ordering mechanism (vector clocks or equivalent) become load-bearing; preserving stakeholder-completeness across synchronizers is the invariant to protect.

## Maintenance

Update this doc as layers land: when Layer 2 defines the typed payload / conformance model, and especially when Layer 3 picks its causality-ordering mechanism (record whether vector clocks were adopted and how the stakeholder-completeness invariant is maintained). Keep the "our synthesis vs. docs" attribution honest.

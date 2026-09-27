# Piece 2a — the ordering authority becomes plural

**Goal:** one participant reads and applies two ordering authorities, and refuses a request on
domain B whose input contract its store holds on domain A. That is the multi-domain claim minus
reassignment.

**Status:** design, 2026-09-26. Branch 2a-1 builds the library half; branch 2a-2 builds the
configuration, the routing, the wire field and the demo.

**Source:** `docs/superpowers/specs/2026-09-20-altcanton-multi-domain-review.md`, "the review"
below. Every finding it names is cited by the review's own section number.

---

## 1. What a domain is here

**A domain is one synchronizer process: one sequencer or counter, one relay, one mediator.** A
participant may read several. Each numbers its sequences from 0, and nothing orders one domain's
sequences against another's.

**`DomainId` is an opaque, configured name** (`altcanton-model::domain`). It refuses an empty name,
`,`, `=` and whitespace, because branch 2a-2's flags split on them. Two names are fixed:
`default`, the domain a node runs when its configuration names none, and `local`, the domain
Layer 1's commit path writes.

**No hash reads a `DomainId`.** Section 3 says why.

## 2. Decisions

The pilot answered the review's open questions on 2026-09-26: "go with your recommendations".
That settles D2, D3 and D5, which follow the review's recommendations. The pilot's coordinator
relayed "Approve all" for the rest the same day, while the pilot was away, and the pilot
approved D1, D4 and D6 to D9 directly that evening.

- **D1. One mediator per domain.** This answers the review's fifth question, and it disposes of
  three findings with no code change: the mediator's sequence deadline (4.4) never sees a foreign
  counter, its settled-roots record (4.1) never sees a foreign root, and neither needs a domain key.
- **D2. One relay per domain, and the counter PDA's seeds stay `["counter", relay_key]`.** Two
  relay keys already give two counters (review section 7).
- **D3. No domain in any hash in 2a.** Section 3.
- **D4. The id is a configured name**, and on the chain path it maps to one counter. Using the
  counter address itself would give the gRPC path no id, and the gRPC path is where every
  non-validator test runs.
- **D5. The store records the domain each contract was created on, and a recipient refuses a view
  whose held target sits on another domain.** Section 4.
- **D6. One apply worker over every stream.** Section 5.
- **D7. Layer 1 writes the domain `local`.** Neo4j's uniqueness constraint ignores a node missing
  any of its properties, so a `Transaction` without a domain would fall outside the
  `(domain, offset)` constraint.
- **D8. A store written before 2a is refused, not migrated.** Its one watermark has no domain, so
  nothing can say which authority it counted.
- **D9. The branch seam is library against binary**, not the review's wire seam. Under D1 and D6
  the review's 2a-ii shrinks to one proto field, because `Settled` needs no key and the pending
  key has to move with the merged worker.

## 3. Why no hash binds the domain

The review's 4.1, round two. `ViewEnvelope` carries the preimage of its root hash in the clear, and
nothing signs it. A replayer holding domain A's envelope recomputes the root hash for domain B and
passes every check on B. **A value bound into an unsigned content hash whose preimage travels
beside it constrains nobody.** What the binding would buy, a distinct identity per domain, is
bought here by keying the participant's pending state on `(domain, root)`, with no wire change.

## 4. The store and the domain check

**One watermark, one cursor and one offset per domain.** The watermark is
`Counter {name:'applied_seq', domain:$d}`, created by its domain's first write. The gap rule and
the fresh-store exemption are unchanged, per domain. `Transaction` and `Created` nodes carry a
`domain` property, and `domain` joins `RESERVED_CREATED`, so no payload field may use the name.

**The offset constraint is `(t.domain, t.offset)`.** `bootstrap` drops the single-property
`tx_offset_unique`, which a store bootstrapped before 2a still carries. Measured 2026-09-26 on
`neo4j:5`: Community Edition accepts the composite uniqueness constraint. Restoring the old one
fails the second domain's sequence 0 with `ConstraintValidationFailed` inside the apply
transaction, which is the review's silence 6: a store error that stops the node.

**`ContractInfo` carries `domain: Option<DomainId>`.** A widened read rather than a second trait
method with a default body, because a default answering `None` would pass every fake silently.

**`check_view_domain` runs beside §9's check 4, in the same per-top pass.** It walks the subtree's
exercise and fetch targets that the subtree does not itself create, reads each from this
participant's store, and refuses a held one (`Active` or `Archived`) whose domain is not the
delivering domain. The reason code is `wrong_domain`, the seventeenth in §7.2's closed set.

- **It reads the subtree against the store, never the view's declared inputs.** An input list is
  the submitter's assertion.
- **A held contract with no recorded domain fails closed.**
- **A contract this participant does not hold is conceded**, as check 4 concedes it. Section 7
  records that as an accept.
- **This is what refuses the fetch-only replay** the review's 4.1 found: check 4 passes a request
  holding only fetches and non-consuming exercises, and the duplicate-contract gate sees only
  creates.

## 5. One worker over every stream

`apply_stream` takes one stream per domain and a route per domain: that domain's mediator
identifier and the orderer its responses go through. Each stream is drained into the one queue,
tagged with its domain, and one serial worker applies from it, so check-then-lock stays free of
races across domains without a lock of its own (review section 7). `LockRegistry` does not change.

- **A verdict is honoured only from the delivering domain's mediator.** The sender on the
  synchronizer's wire is whatever a submitter claims, so a forger on B can use A's mediator name.
  This comparison was the review's silence 7 and the load-bearing guard of its 4.1.
- **`ApplyState`'s pending entries key on `(domain, root)`.** With two mediators, a verdict or a
  notice from B naming a root pending on A would otherwise settle or release A's request.
- **A root already in flight on any domain is refused before validation.** The lock registry
  keys on the root alone, so a second copy on another domain draws `duplicate_request`. No honest
  request is ordered twice.
- **The end of any one stream stops the node.** Delivery is live-only, so a node that kept
  applying one domain would fall silently behind the other.
- **The outcome a client waits for carries its domain**, so a copy settled on another domain is
  not taken as this request's answer.

## 6. What branch 2a-2 adds

- **`--domain` blocks.** A participant's per-domain flags are `--synchronizer` or the chain flags,
  `--mediator` and `--party-map`; every other flag is the node's own. A command line with no
  `--domain` is one domain, `default`. A per-domain flag before the first `--domain` is refused,
  because it would name no block.
- **Refusals at parse time:** a repeated domain; two domains sharing a mediator name; two chain
  domains sharing a relay key; a block's map hosting a party on this node that `--parties` omits.
  The last applies to named blocks only, so a command line written before 2a keeps its meaning.
  Two domains without `--store-uri` are refused too: only the apply loop merges streams.
- **Routing.** A request routes to the one domain its inputs sit on. A named domain must agree
  with it; a request with no inputs takes the named domain, or the only configured one. Anything
  else is refused before ordering: `INVALID_ARGUMENT` for the client's error, and
  `FAILED_PRECONDITION` when this node's store records no domain for an input or the inputs sit on
  a domain this node does not order on. A submitter the routed domain's map does not place on this
  node is `INVALID_ARGUMENT` too. The response names the domain.
- **Each synchronizer is declared its own map's parties.** A named block with a non-empty map
  subscribes with the parties that map places on this node, because a gRPC synchronizer refuses a
  declared set that differs from its map. Every domain is opened before any is subscribed.
- **`SequencedMessage.domain`.** The synchronizer's `--domain` stamps it, and so does the chain
  reader's configuration. A participant stream delivering another domain's stamp stops the node.
  **The check has teeth on the gRPC path only**: the chain reader stamps its own configuration,
  and there the counter's derivation from the relay key is the guard. **The mediator makes no
  such check**: on the gRPC path its inbox is its own process's sequencer, and on the chain path
  the stamp is again its own configuration, so a comparison could not fail.
- **A demo**, `cargo xtask demo-multidomain-up`: one participant, two gRPC synchronizers. The chain
  variant, two counters on one validator, and its end-to-end test are not built.

## 7. Accepted gaps

- **A recipient that holds none of a request's targets cannot apply the domain check.** It
  concedes, as check 4 does. Piece 2b's causal summary would have given it one, and the pilot
  dropped 2b on 2026-09-26, so this gap stays accepted.
- **So a replay reaching only participants that hold none of its targets is not refused by 2a.**
  Every participant that does hold one refuses it.
- **The mediator checks no domain.** Under D1 it sees one domain and holds no contracts.
- **A store from before 2a is refused, not migrated** (D8).

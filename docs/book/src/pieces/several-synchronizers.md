# Several synchronizers

One participant can connect to several **domains**. A domain is one ordering authority, with its own sequencer (or chain counter) and its own mediator. The participant reads one stream per domain, keeps separate bookkeeping for each, and applies them all through one serial worker. A transaction runs on one domain. When its inputs sit on several, the submitting participant first moves them to the one it picks, as Canton's router does.

## The problem

Before this piece a participant knew one ordering authority, and a second one broke it:

- **Sequence numbers collided.** Every domain numbers from 0, so the second domain's sequence 0 clashed with the first's.
- **A request could be replayed on another domain.** A fetch-only request creates nothing, so no duplicate check would catch the copy.
- **Verdicts could be confused.** A verdict from domain B's mediator could settle a request pending on A.
- **A client could not say where a request should go.**

## How it works

**Bookkeeping per domain.** A participant keeps one watermark and one chain cursor per domain, and a transaction's id is `[domain, offset]`. Every transaction and contract records the domain that ordered it. A domain is named by a configured string; `default` is the domain a node runs when it names none, and `local` is Layer 1's.

**One worker over every stream.** Each domain's stream drains into one queue, and one worker applies from it, so "check, then lock" stays race-free across domains with no extra locking. The worker counts a verdict only from the delivering domain's own mediator, keys pending requests by `(domain, root hash)`, refuses a root already in flight on any domain, and stops the node if any stream ends, with an error, so the process exits non-zero: a synchronizer that reaps a lagging subscriber ends its stream cleanly, and delivery is live-only. Each message carries the domain that ordered it, and a stream delivering another domain's stamp stops the node.

**The domain check.** Before locking, a recipient reads every contract a view's subtree uses but does not create. If it holds one and that contract sits on another domain, it rejects the view under `wrong_domain`. It reads the subtree itself, not the submitter's declared inputs. This check refuses the fetch-only replay. A contract it does not hold is conceded here; the inactive-input check of the [transaction lifecycle](../architecture/transaction-lifecycle.md) rejects it instead when a stakeholder of it confirms on this participant, since such a host would hold it on this domain.

**Routing.** After interpreting a request, the submission service picks one domain for it, as Canton's router does. A domain is **admissible** when this participant may submit there for every submitter, and some participant there hosts every informee. When the inputs all sit on one domain that can serve every informee and the client named no other, the request goes there, and is refused if that domain is not admissible. A request with no inputs goes to the named domain, or to the best admissible one. Otherwise the router ranks the admissible domains, or takes the named one, and **reassigns every input that sits elsewhere** before it orders the transaction. The rank is Canton's: `--priority` first (higher wins), then the fewest reassignment batches, then the fewest contracts moved, then the domain id.

Each move is an ordinary [reassignment](reassignment.md), one per contract, run concurrently. Its submitter is the first submitter, in party-id order, who is a stakeholder of the contract and can reassign it from this participant; an [external party](party-keys.md) never is, since its unassignment needs its own signature. **The moves are separate, earlier commits.** A move that fails fails the call with `ABORTED`, naming the contract, and the transaction is never ordered. A transaction rejected after its moves leaves the moved contracts where they went. Still refused before anything moves: a contract in transit, an input on a domain this participant does not read, and an input no submitter can move. `Prepare` routes, and `Execute` moves.

No transaction hash includes the domain. At the time a replayer could recompute any hash binding, so the store check and the `(domain, root)` key carry that protection. [Party keys](party-keys.md) later signed requests over the domain.

## Using it

A participant opens one block per domain with `--domain <id>`. The flags up to the next `--domain` belong to that block: `--synchronizer` or the chain flags, `--mediator` and `--topology-key`. `--priority <n>`, 0 by default, ranks the domain for the router. The rest belong to the node.

```sh
altcanton-participant --id p1 --store-uri ws://127.0.0.1:8000 --store-pass password \
  --signing-keypair p1.json --listen 127.0.0.1:50061 --component counter=counter.wasm \
  --domain domain-a --synchronizer http://127.0.0.1:50051 --mediator med-a --topology-key <key-a> \
  --domain domain-b --synchronizer http://127.0.0.1:50052 --mediator med-b --topology-key <key-b>
```

The parser refuses a domain given twice, two domains with one mediator name, two chain domains with one relay key, and several domains without a store. A client sets the optional `domain` on `SubmitCommandsRequest` to pull every input to that domain, and reads the domain back from the response. `just demo-multidomain-up` runs it; its step 7 is one command whose inputs sit on both domains.

## Compared with Canton

What Canton calls a synchronizer, we call a domain. As in Canton, each orders independently, a participant connects to several, there is **no global order across them**, and a transaction runs on one. As in Canton, the router moves inputs for the client, ranks domains by priority before the number of moves, and rolls nothing back (read at `3694e3f` on 2026-12-03). Unlike Canton, it moves one contract per reassignment, where Canton batches contracts with the same mover, source and stakeholders, and it never moves a contract for an external party. There is one mediator per domain, not a group.

An earlier plan ordered a party's events across domains with vector clocks. Canton's code at the revision read has no cross-synchronizer causality tracking, so we dropped that plan on 2026-09-26.

## Limits

- A recipient holding none of a request's targets cannot apply the domain check, so a replay reaching only such participants is not refused by it. Request signatures narrow this.
- The mediator checks no domain; it holds no contracts.
- A transaction runs on one domain. Nothing is atomic across domains: the router only saves the client the separate moves.
- A router move whose assignment fails leaves the contract in transit until a stakeholder's `Assign` call or the automatic assignment finishes it ([Reassignment](reassignment.md), issue [#245](https://github.com/gyorgybalazsi/alt-canton/issues/245)).
- Pulling many inputs costs two ordered requests per contract, where Canton's batches cost two per group.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-2a-plural-ordering-authority-design.md), the [router design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-12-03-altcanton-synchronizer-router-design.md) and the [multi-domain review](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-20-altcanton-multi-domain-review.md)
- PRs [#177](https://github.com/gyorgybalazsi/alt-canton/pull/177), [#179](https://github.com/gyorgybalazsi/alt-canton/pull/179), [#198](https://github.com/gyorgybalazsi/alt-canton/pull/198), [#248](https://github.com/gyorgybalazsi/alt-canton/pull/248)

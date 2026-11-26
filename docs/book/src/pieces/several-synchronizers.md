# Several synchronizers

One participant can connect to several **domains**. A domain is one ordering authority, with its own sequencer (or chain counter) and its own mediator. The participant reads one stream per domain, keeps separate bookkeeping for each, and applies them all through one serial worker. Each request goes to the one domain its input contracts sit on.

## The problem

Before this piece a participant knew one ordering authority, and a second one broke it:

- **Sequence numbers collided.** Every domain numbers from 0, so the second domain's sequence 0 clashed with the first's.
- **A request could be replayed on another domain.** A fetch-only request creates nothing, so no duplicate check would catch the copy.
- **Verdicts could be confused.** A verdict from domain B's mediator could settle a request pending on A.
- **A client could not say where a request should go.**

## How it works

**Bookkeeping per domain.** A participant keeps one watermark and one chain cursor per domain, and a transaction's id is `[domain, offset]`. Every transaction and contract records the domain that ordered it. A domain is named by a configured string; `default` is the domain a node runs when it names none, and `local` is Layer 1's.

**One worker over every stream.** Each domain's stream drains into one queue, and one worker applies from it, so "check, then lock" stays race-free across domains with no extra locking. The worker counts a verdict only from the delivering domain's own mediator, keys pending requests by `(domain, root hash)`, refuses a root already in flight on any domain, and stops the node if any stream ends. Each message carries the domain that ordered it, and a stream delivering another domain's stamp stops the node.

**The domain check.** Before locking, a recipient reads every contract a view's subtree uses but does not create. If it holds one and that contract sits on another domain, it rejects the view under `wrong_domain`. It reads the subtree itself, not the submitter's declared inputs. This check refuses the fetch-only replay. A contract it does not hold is conceded, as consistency concedes it.

**Routing.** The submission service picks one domain per request: the domain all its inputs sit on. A client may name a domain, and it must agree. A request with no inputs goes to the named domain, or to the only one configured. Anything else is refused before ordering, so a mistake costs no ordering fee: inputs on two domains, a named domain that contradicts them, a create with no domain on a multi-domain node, or a contract in the middle of a [reassignment](reassignment.md).

No transaction hash includes the domain. At the time a replayer could recompute any hash binding, so the store check and the `(domain, root)` key carry that protection. [Party keys](party-keys.md) later signed requests over the domain.

## Using it

A participant opens one block per domain with `--domain <id>`. The flags up to the next `--domain` belong to that block: `--synchronizer` or the chain flags, `--mediator` and `--topology-key`. The rest belong to the node.

```sh
altcanton-participant --id p1 --store-uri ws://127.0.0.1:8000 --store-pass password \
  --signing-keypair p1.json --listen 127.0.0.1:50061 --component counter=counter.wasm \
  --domain domain-a --synchronizer http://127.0.0.1:50051 --mediator med-a --topology-key <key-a> \
  --domain domain-b --synchronizer http://127.0.0.1:50052 --mediator med-b --topology-key <key-b>
```

The parser refuses a domain given twice, two domains with one mediator name, two chain domains with one relay key, and several domains without a store. A client sets the optional `domain` on `SubmitCommandsRequest` and reads it back from the response. `cargo xtask demo-multidomain-up` runs it.

## Compared with Canton

What Canton calls a synchronizer, this project calls a domain. As in Canton, each orders independently, a participant connects to several, there is **no global order across them**, and a transaction runs on one. Unlike Canton, the router never moves inputs for you: a request whose inputs sit on two domains is refused, and the client [reassigns](reassignment.md) first. There is one mediator per domain, not a group.

An earlier plan ordered a party's events across domains with vector clocks. Canton's code at the revision read has no cross-synchronizer causality tracking, and that plan was dropped on 2026-09-26.

## Limits

- A recipient holding none of a request's targets cannot apply the domain check, so a replay reaching only such participants is not refused by it. Request signatures narrow this.
- The mediator checks no domain; it holds no contracts.
- A request uses one domain.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-2a-plural-ordering-authority-design.md) and the [multi-domain review](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-20-altcanton-multi-domain-review.md)
- PRs [#177](https://github.com/gyorgybalazsi/alt-canton/pull/177), [#179](https://github.com/gyorgybalazsi/alt-canton/pull/179), [#198](https://github.com/gyorgybalazsi/alt-canton/pull/198)

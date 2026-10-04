# Several synchronizers (piece 2a)

One participant can connect to several domains. A domain is one ordering authority, with its own
sequencer (or chain counter) and its own mediator. The participant reads one stream per domain,
keeps separate bookkeeping for each, and applies all of them through one serial worker. Each
request goes to the single domain its input contracts sit on. A request whose contract sits on a
different domain from the one that ordered it is refused.

## What problem it solves

Before this piece a participant knew exactly one ordering authority. Its watermark, its chain
cursor and its transaction offsets were each a single number, and nothing recorded which authority
a contract came from. Several things broke as soon as a second synchronizer appeared:

- **Sequence numbers collided.** Every domain numbers its messages from 0, so the second domain's
  sequence 0 broke the store's uniqueness rule on transaction offsets and stopped the node.
- **A contract could be replayed across domains.** A request's envelope carries the preimage of its
  own root hash, unsigned at the time, so a copy of a request ordered on domain A could be
  re-ordered on domain B. A request that only fetches contracts creates nothing, so no
  duplicate-contract check would catch the copy.
- **Verdicts could be confused.** Both binaries call their mediator `mediator` by default. A verdict
  from B's mediator, or a forger using that name on B, could settle a request that was pending on A.
- **A client had no way to say where a request should go**, and an answer gave no hint which
  domain's sequence numbers it was counting.

Piece 2a fixes these without adding a domain to any hash. Most of the protection comes from local
bookkeeping on each participant.

## How it works

### What a domain is

A domain is one synchronizer process, made of one sequencer or counter, one relay (on the chain
path) and **one mediator**. Each domain numbers its sequences from 0, and nothing orders one
domain's sequences against another's. Domains are named by a configured, opaque `DomainId`. A name
may not be empty and may not contain `,`, `=` or whitespace. Two names are reserved:

- `default` is the domain a node runs when its configuration names no domain.
- `local` is what Layer 1's single-graph commit path writes.

### Separate bookkeeping per domain

A participant's store keeps one watermark per domain (`Counter {name:'applied_seq', domain:$d}`),
one chain cursor per domain, and enforces offset uniqueness on the pair `(domain, offset)`. Every
transaction and every created contract records the domain that ordered it. The gap rule (the next
sequence applied must be exactly one past the watermark) and the fresh-store exemption work as
before, separately for each domain. A store written before piece 2a has a watermark with no domain,
so nothing can say which authority it counted. Such a store is refused at startup, not migrated.

### One worker over every stream

```text
 domain-a sequencer ──stream──┐
                              ├──► one queue, each item tagged with its domain ──► apply worker
 domain-b sequencer ──stream──┘                                                       │
                                                         per-domain watermark, cursor ◄┘
```

Each domain's stream is drained into one queue, and one serial worker applies from it. Because one
worker sees every domain in turn, "check, then lock" for in-flight contracts stays race-free across
domains with no extra locking. That worker enforces four rules:

- **A verdict counts only if it comes from the delivering domain's own mediator.** The mediator
  name is compared per domain.
- **Pending requests are keyed by `(domain, root hash)`**, so a verdict or settlement notice on B
  cannot settle or release a request pending on A.
- **A root already in flight on any domain is refused** under `duplicate_request`. An honest client
  never orders one request twice.
- **If any one stream ends, the node stops.** Delivery is live-only, so a node that kept applying
  one domain after losing another would quietly fall behind it.

Each sequenced message carries the domain that ordered it. A gRPC synchronizer stamps its own
`--domain`. The chain reader stamps the domain from its own configuration. If a participant's
stream delivers a message stamped with another domain, the node stops. On the gRPC path this check
does real work, because a misconfigured block would otherwise read the wrong synchronizer. On the
chain path the reader builds the stamp itself, so the real guard there is that the counter's
address is derived from the domain's relay key.

### The domain check at every recipient

Before it locks anything, a recipient walks the view's subtree. It looks at every exercise and
fetch target that the subtree does not itself create, and reads that contract from its own store.
If it holds the contract (active or archived) and the contract sits on a domain other than the one
that delivered the view, it rejects the view with the reason code `wrong_domain`. A held contract
with no recorded domain also fails. A contract the recipient does not hold is conceded, which is
the same rule consistency checking follows.

The check reads the subtree itself, not the view's declared input list, because the declared list
is only the submitter's claim. This check is what refuses the fetch-only replay described above.

### Routing a request

```text
client                     participant                        domain-a        domain-b
  │ SubmitCommands(domain?)    │                                  │               │
  │───────────────────────────►│ read each input's domain        │               │
  │                            │ all inputs on domain-a?          │               │
  │                            │ named domain agrees?             │               │
  │                            │──────── order ──────────────────►│               │
  │                            │◄─────── verdict (med-a) ─────────│               │
  │◄── response, domain=domain-a                                  │               │
```

The submission service picks one domain for each request:

1. All the request's inputs must sit on the same domain, and that domain is the route.
2. If the client names a domain, it must match the inputs' domain.
3. A request with no inputs (creates only) goes to the domain the client names. If the client
   names none, it goes to the only configured domain.

Anything else is refused before the request is ordered, so a client mistake costs no ordering (and
on the chain path, no fee). A client error returns `INVALID_ARGUMENT`: inputs on two domains, a
named domain that contradicts the inputs, a create with no domain named while several are
configured, or a submitter that the routed domain's topology does not place on this participant.
A problem on the participant's side returns `FAILED_PRECONDITION`: an input whose domain the store
did not record, or one sitting on a domain this participant does not order on. A contract in the
middle of a move between domains is also refused here (see [Reassignment](reassignment.md)). The
response names the domain whose sequence numbers it reports.

### No domain in any hash

No transaction hash includes the domain. At the time, the envelope carried its own unsigned
preimage, so a replayer could simply recompute any domain bound into the hash, and the binding
would stop nobody. The per-domain store check above and the `(domain, root)` pending key give the
protection a binding would have given. Piece 5 later signed requests over the domain, which closes
replay by a third party separately.

## Using it

A participant opens one block per domain with `--domain <id>`. The flags that follow, up to the
next `--domain`, belong to that block: `--synchronizer` (or the chain flags such as
`--ordering solana`, `--rpc-url`, `--relay`, `--relay-key` and `--keypair`), `--mediator` and
`--topology-key`. Every other flag, such as `--id`, `--store-uri`, `--listen`, `--component` and
`--signing-keypair`, belongs to the node as a whole.

```sh
altcanton-participant --id p1 --store-uri bolt://localhost:7787 \
  --signing-keypair p1.json --listen 127.0.0.1:50061 --component counter=counter.wasm \
  --domain domain-a --synchronizer http://127.0.0.1:50051 --mediator med-a --topology-key <key-a> \
  --domain domain-b --synchronizer http://127.0.0.1:50052 --mediator med-b --topology-key <key-b>
```

A command line with no `--domain` is a single domain named `default`, so command lines written
before piece 2a still work. The parser refuses:

- a domain given twice;
- two domains with the same mediator name (both binaries default to `mediator`, so set
  `--mediator` in each block);
- two chain domains with the same `--relay-key`, because they would read the same counter;
- a per-domain flag before the first `--domain` when blocks are used;
- more than one domain without `--store-uri`, since only the apply loop can merge several streams.

Each synchronizer takes `--domain <id>` (default `default`) and stamps it on every message.

A client chooses a domain with the optional `domain` field of `SubmitCommandsRequest`, and reads
`domain` from the response.

To see it run:

```sh
cargo xtask demo-multidomain-up           # one participant, two gRPC synchronizers
cargo xtask demo-multidomain-up solana    # the same against two counters on one validator
```

The demo creates a counter on each domain. It then shows a request naming the wrong domain being
refused before it is ordered, the same request being routed by its input, and a create naming no
domain being refused. Steps 6 and 7 move a contract and use it on its new domain. At the end it
prints one watermark per domain. Stop it with
`pkill -f demo_multidomain && cargo xtask neo4j-layer3-stop`, and add
`&& cargo xtask validator-stop` after a Solana run.

## How it relates to Canton

What Canton calls a synchronizer, this project calls a domain. Several things match Canton:

- **Each synchronizer orders independently**, and a participant connects to several.
- **There is no global order across domains.** Canton's multi-synchronizer documentation says it
  offers no global causality on the update stream, and only each synchronizer's own projection is
  causally consistent. Piece 2a keeps the same property: offsets are compared only within one
  domain.
- **A transaction runs on one synchronizer**, and its inputs must sit there.

Some things differ:

- **Vector clocks were dropped.** An earlier plan, piece 2b, was to order a party's events across
  domains with privacy-aware vector clocks. Reading Canton's code turned up no cross-synchronizer
  causality tracking in the current revision, and the pilot dropped 2b on 2026-09-26. Theory
  documents that still claim Canton uses vector clocks are out of date.
- **The router never moves inputs.** Canton's router picks a synchronizer, reassigns any input that
  is not already there, waits for each move to finish, and only then submits the transaction.
  Here a request whose inputs sit on two domains is simply refused. The client moves contracts
  first with an explicit reassignment.
- **There is exactly one mediator per domain**, rather than Canton's mediator groups.
- **A domain id is a configured name**, not a cryptographic identifier.

## Limits and accepted gaps

- **A recipient that holds none of a request's targets cannot apply the domain check.** It
  concedes, as the consistency check does. The causal summary from the dropped piece 2b would have
  given it a way to check, so this gap stays accepted.
- **So a replay that reaches only participants holding none of its targets is not refused by this
  check.** Every participant that does hold a target refuses it. Request signatures (piece 5)
  narrow this further.
- **The mediator checks no domain.** It sees only its own domain and holds no contracts.
- **A store written before piece 2a is refused, not migrated.**
- **A request uses one domain.** No transaction spans two domains. To use contracts that sit on
  different domains, first move them with a reassignment.
- **Delivery is live-only**, so if one stream ends the node stops rather than running on part of
  its domains.

## Further reading

- [Piece 2a design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-2a-plural-ordering-authority-design.md)
- [Multi-domain review](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-20-altcanton-multi-domain-review.md)
- [Canton reassignment reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-canton-reassignment-reading.md) (section 6 explains why piece 2b was dropped)
- PR [#177](https://github.com/gyorgybalazsi/alt-canton/pull/177): per-domain store, domain check and one worker
- PR [#179](https://github.com/gyorgybalazsi/alt-canton/pull/179): configuration, routing, the domain on the wire, the demo
- PR [#198](https://github.com/gyorgybalazsi/alt-canton/pull/198): the Solana variant of the demo and its end-to-end test

# Where the time goes at Canton scale: ranked bottlenecks

Issue #274. Measured on 2026-12-05 at `99285d6` plus this PR's benches, on a 4-core cloud
container with 16 GB of memory. Each number comes from a single run, and repeated runs moved by up
to 20%. This report ranks costs; it does not fix any of them.

## How it was measured

Four benches, all new or rebased in this PR:

| Bench | What it times |
|---|---|
| `cargo bench -p altcanton-validation --bench alloc_profile` | One table: every CPU stage on the request path, with its median time over five runs and its heap allocations. It runs without the Wasm. |
| `cargo bench -p altcanton-validation --bench pipeline` | The same stages under Criterion. Use its numbers when quoting a single stage. |
| `cargo bench -p altcanton-execution --bench wasm_reinterpret` | The submitter's interpretation and the recipient's check 3, with the committed fixtures. |
| `cargo bench -p altcanton-view --bench store_throughput` | SurrealDB: the snapshot read before §9's checks, `apply_views`, and a stream of small applies. It starts its own in-memory `surreal` server (4.0.1 for this report's numbers), and skips itself when the program is missing. |

`altcanton_testkit::scale` generates the transactions. Each one passes Layer 1 and check 2, and
its creates and inputs carry real salted ids and nested payloads (five scalars and a list of two
records). There are four shapes: `wide` (one exercise with N leaves), `balanced` (fan-out 10),
`deep` (a chain of exercises 100 deep, as deep as `MAX_DEPTH` lets a guest build) and `chain` (four
leaves per exercise, so 200 and 400 exercises deep at 1,000 and 2,000 nodes). The CPU benches spread fifty parties over ten participants.

**A guest can build at most 1,000 actions** (`limits::MAX_NODES`). So any 10,000-node transaction
below came from a peer, not from a contract. For an honest submitter, read the 1,000-node rows.
For a recipient, read the 10,000-node rows too: a hostile submitter can send one, and the
recipient pays before it can reject it.

## Ranking

Ranked by what a node pays per transaction at the sizes it will meet.

| # | Cost | Measured | Grows with |
|---:|---|---|---|
| 1 | **SurrealDB apply** (`apply_views`) | 7 ms per node, so a 1,000-node transaction takes 7.1 s. Applying a 4,000-node transaction took 28.6 s, and anything past about 4,200 nodes passes the 30 s `CALL_TIMEOUT`, which stops the node. A stream of one-create transactions ran at 108 per second. | nodes, linearly |
| 2 | **Snapshot reads** before §9's checks (`snapshot_for_subtrees`) | 1.5 ms per referenced contract, one round trip each, in sequence: 0.5 s for 334 inputs, 2.1 s for 1,334 | inputs, linearly |
| 3 | **Wide envelopes' spines** (`envelope_for`, check 1) | For `wide`/10k, the ten envelopes' spines carry 15.6 M sibling hashes, which is **500 MB** on the wire. Building them takes 532 ms; one recipient's check 1 takes 61 ms and allocates 186 MB | tops × fan-out of the ancestors |
| 4 | **Informee tree and check 7** | 1.50 s and 2.16 s at `deep`/10k; 1.11 s and 1.15 s at `chain`/2k, with 2.5 to 3 GB allocated | nodes × depth |
| 5 | **Wasm, check 3** | 0.5 ms per view, so about 0.25 s for a 1,000-node transaction. A lone view costs 2.6 ms, most of it the 2 ms of building the envelope's interpreter. A `Place` on a book of 2,000 orders takes 45 ms, and on a book of 5,000 it **runs out of fuel** | views; payload size per call |
| 6 | Building the ten envelopes, apart from #3 | 0.79 s at `balanced`/10k, 0.96 s at `deep`/10k, and 1.0 to 1.1 GB allocated | participants × views |
| 7 | `decompose` | 90 to 170 ms at 10k | nodes (and depth) |
| 8 | Cloning and `String` ids | Cloning the transaction takes 15 to 18 ms and 180 k allocations at 10k. Cloning its views takes 22 to 36 ms | nodes |
| 9 | Projection for one participant's five parties | 40 ms at 10k | parties × nodes |
| 10 | Root hash, Layer 1, signatures | Root hash 16 to 20 ms and Layer 1 8 to 11 ms at 10k; signing and verifying under 0.1 ms | nodes; constant |

### 1. SurrealDB apply is the ceiling

`store_throughput`, in ms (`seed` writes the inputs as one transaction of root creates):

| fixture | nodes | inputs | seed | snapshot | apply | apply nodes/s |
|---|---:|---:|---:|---:|---:|---:|
| wide/250 | 250 | 84 | 464 | 127 | 1,858 | 135 |
| wide/1000 | 1000 | 334 | 1,821 | 518 | 7,115 | 141 |
| wide/2000 | 2000 | 667 | 3,622 | 1,043 | 14,829 | 135 |
| wide/4000 | 4000 | 1334 | 6,980 | 2,119 | 28,649 | 140 |
| balanced/1000 | 1000 | 370 | 2,352 | 581 | 7,504 | 133 |
| balanced/4000 | 4000 | 1481 | 8,151 | 2,183 | 29,145 | 137 |

| stream | transactions | ms per transaction | transactions/s |
|---|---:|---:|---:|
| one create each | 300 | 9.24 | 108 |

The cost is linear in nodes and does not depend on the shape. During a 4,000-node apply, the
`surreal` process held one core at 100% and the bench process sat idle, so the time is spent in
the server running the one `BEGIN … COMMIT` script. It is not spent building the script or on
the network. It is about two orders of magnitude above everything on the CPU side: applying a
1,000-node transaction costs more than every CPU stage at 10,000 nodes put together.

The rule that a write is one script, run inside a transaction, is what makes the apply atomic
(CLAUDE.md). That rule is also why a large transaction cannot be split across calls without a
design change. The next step is to profile which statements cost the most: the record
`CREATE`s, the `RELATE`s under their unique `[in, out]` indexes, the party upserts, or the
payload projection. Batching per table (`INSERT` of many records, `INSERT RELATION`) is the
obvious candidate.

These numbers come from the in-memory engine. A persistent one (RocksDB or SurrealKV) adds disk
I/O on top. Nothing here measures it.

### 2. Snapshot reads are one round trip per contract

`snapshot_for` calls `contract_info_async` once per id, in sequence, at about 1.5 ms each. One
query for the whole set (`WHERE contract_id IN $ids`) would replace N round trips with one.

### 3. A wide transaction's spines grow with the square of its width

`collect_tops` gives every top a full copy of its spine, and every `AncestorStep` carries every
sibling's hash. A wide parent with W children and T of them tops in one envelope ships T × W
hashes. For `wide`/10k, that is 314 tops × 6,666 siblings in participant 1's envelope alone.
`balanced` and `deep` stay at 0.6 to 1.7 MB. Canton sends each participant one Merkle tree with
the unseen branches blinded, so a shared ancestor appears once. Sharing ancestor steps between
the tops of one envelope would do the same here. Check 1's `contains` over the sibling list is
linear, so the recipient's work also grows as T × W.

### 4. The informee tree and check 7 grow with nodes × depth

Both findings from 2026-12-01 stand after the rebase. `view_hash` recurses into every subview
without memoising, and `push_view` calls it, and `subview_hashes` calls it again, for every
view. Check 7 (`check_view_informees`) runs `subtree()` and `inputs_deep()` again for every view
of a top. On `deep`/10k these two stages take 1.5 s and 2.2 s, against 18 ms for the root hash
over the same tree. Hashing bottom-up once per view, and reassembling each top once, makes both
linear. The vetting check in `whole_subtree_checks` also calls `subtree()` for every view, so it
has the same pattern; no bench times it yet. Check 7 runs on the recipient, so a peer can make every recipient pay this before the
request is rejected.

### 5. The Wasm costs per call, and large payloads hit the fuel limit

`wasm_reinterpret`, in ms (one `Interpreter` per run, as a node builds one per envelope; building
one over a cached component takes 2 to 3 ms):

| increments | nodes | views | interpret | check 3, every top | per view |
|---:|---:|---:|---:|---:|---:|
| 1 | 2 | 1 | 2.64 | 2.60 | 2.60 |
| 10 | 20 | 10 | 6.87 | 13.64 | 1.36 |
| 100 | 200 | 100 | 49.29 | 50.01 | 0.50 |
| 499 | 998 | 499 | 231.49 | 267.48 | 0.54 |

| book orders | interpret `Place` | check 3 |
|---:|---:|---:|
| 10 | 3.41 | 3.34 |
| 100 | 4.86 | 4.97 |
| 1,000 | 21.08 | 23.01 |
| 2,000 | 40.52 | 45.05 |
| 5,000 | out of fuel | |

Each view here is a top of its own, and check 3 runs once per top. Each top runs one fresh
component instance, so it costs about half a millisecond however small the contract is. The
first rows include the 2 ms of building the interpreter, and the 10-increment row is a noisy
run: an earlier run read 7.2 ms. The total grows as views × recipients. A payload's size moves one
call's cost linearly, and the per-transaction fuel (#217) caps it: between 2,000 and 5,000 orders,
`Place` runs out of fuel. Only `Place` was measured; `Best` copies the same book in, so it
likely hits the same limit. That cap is a contract-language limit, not a
performance one, but authors will meet it. A Daml `OrderBook` of that size would still run.

### 6 to 10. CPU stages that are not bottlenecks yet

Times in ms at 10,000 nodes, from `alloc_profile`:

| stage | wide | balanced | deep | chain/2k |
|---|---:|---:|---:|---:|
| Layer 1 `validate` | 7.9 | 8.6 | 11.0 | 1.2 |
| projection, one participant | 39.3 | 42.1 | 40.5 | 6.8 |
| `decompose` | 90.2 | 99.4 | 170.1 | 51.4 |
| root hash | 16.5 | 20.0 | 18.2 | 2.9 |
| informee tree | 74.9 | 160.1 | **1,500.5** | **1,112.1** |
| ten envelopes | 532.0 | 791.5 | 959.6 | 136.2 |
| transaction clone | 17.8 | 15.5 | 18.2 | 2.1 |
| views clone | 22.4 | 35.5 | 31.2 | 4.1 |
| sign | 0.013 | 0.015 | 0.013 | 0.013 |
| check 1 (inclusion) | **61.2** | 7.8 | 16.7 | 2.7 |
| checks 2 and 4 (whole subtree) | 1.3 | 17.2 | 66.5 | 8.3 |
| input contracts (L4, L5) | 0.0 | 2.9 | 6.7 | 1.4 |
| check 7 (per-view informees) | 1.0 | 35.1 | **2,161.6** | **1,146.1** |
| checks 8 and 6, envelope consistency | 1.1 | 21.4 | 56.5 | 8.0 |

A Criterion run of `pipeline` agreed with this table to within 25% on every stage it was
checked against. The widest gap was the `deep` envelopes: 0.70 s under Criterion against 0.96 s
here. Ranks 3 and 4 hold under both.

In `wide`, a fetch informs only the root exercise's owner, who is not hosted on participant 1, so
that participant's envelope holds only create views. Those carry no input contracts, so the
input-contracts row measures nothing there, and every `wide` recipient row measures create views
only. The full table, with allocation
counts and the 1,000-node rows, is printed by `alloc_profile`.

The tree's layout as nested `Vec`s is cheap to walk: `preorder_nodes` takes 0.04 to 0.13 ms at
10k. Its cost shows up in cloning, where every party and contract id is its own `String`, and
that cost is in the tens of milliseconds. Interning ids would help, but only after #1 to #4.

## What changed since the first run (2026-12-01)

The ranking of the CPU stages is unchanged. Salted ids, the ledger time and nested payloads made
`decompose` 16% to 130% slower and the envelopes 50% to 70% slower at 10k, because a payload
has more nodes and a create carries a salt, a time and a package. The informee tree and check 7 got slower in
proportion. The SurrealDB, Wasm and spine-size measurements are new.

## Not measured

- A persistent SurrealDB engine, and two participants writing to one server.
- The gRPC transport and protobuf encoding of an envelope. The 500 MB of hashes in rank 3 is
  counted, not sent.
- `check_view_coverage` (piece 4) and the vetting check, which read the topology.
- ACS commitments, which run after an apply, in a script of their own.

## Signature sizes and costs with ML-DSA-65 (#306, stage B)

Measured on 2026-12-08 on the same 4-core cloud container, with
`cargo test --release -p altcanton-proto --test signature_sizes -- --nocapture`. Each message is
encoded twice, signed by an Ed25519 key and by an ML-DSA-65 key, with every other field equal and
no views, so the growth is the signatures' and keys' alone and adds to a message of any size. The
test asserts the sizes; the times are one run's medians.

| Message | Ed25519 | ML-DSA-65 | Growth |
|---|---:|---:|---:|
| view envelope (request + party signature) | 294 B | 6789 B | +6495 B |
| informee tree | 208 B | 3455 B | +3247 B |
| confirmation response | 183 B | 3430 B | +3247 B |
| verdict | 140 B | 3387 B | +3247 B |
| settlement notice | 149 B | 3396 B | +3247 B |
| member key rotation (topology ledger) | 370 B | 12034 B | +11664 B |

| Operation | Ed25519 | ML-DSA-65 |
|---|---:|---:|
| sign (median of 200) | 21.4 µs | 773.8 µs |
| verify (median of 200) | 53.1 µs | 274.6 µs |

Each signature copy grows by 3,247 bytes, so the crypto agility design's estimate stands: a
two-participant transaction's nine copies grow from about 0.6 KB to about 30 KB, and each member key
rotation adds about 12 KB to the topology ledger every participant folds from sequence 0. Against
ranks 1 to 4 above these are small: a 1,000-node transaction's envelopes already run to megabytes,
and its apply takes seconds. The mediator signs one verdict and one notice per request, about
1.5 ms of signing with ML-DSA-65, and a participant verifies one request signature per envelope,
0.27 ms. Neither enters the ranking at the sizes above.

**One limit to watch is gRPC's.** tonic decodes at most 4 MiB per message by default, and no
server here raises it. A participant's `SubmitRequest` carries every recipient's envelope, each
with its own copy of the request signature, so with ML-DSA-65 that signature alone fills 4 MiB at
about 1,250 recipient envelopes, and at about 630 when an external submitter's signature rides
along. Rank 3's spines reach the limit far sooner for wide transactions, so this adds no new
ceiling today, but it lowers the one there is.

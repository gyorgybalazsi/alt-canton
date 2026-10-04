# Hashes, views and the wire

In alt-canton a hash is not a checksum: it is what lets parties who each see a different part of a
transaction agree that they are looking at the same transaction. The view tree is a Merkle tree,
the root hash is the transaction's identity, and every check that compares one party's story with
another's reduces to recomputing a hash. This page explains how those hashes are built, which
attacks each design choice closes, and how the protobuf wire treats every incoming byte as
untrusted.

## Why hashing carries security here

Canton blinds a view by encrypting it and sending the key only to that view's informees. alt-canton
blinds a view by sending it only to those participants ([3d §2][3d]). Either way, no single
process sees the whole transaction, and the submitter is the only party that built it. So the
system has to stop a dishonest submitter from telling different recipients different stories. The
hashes are how it does that:

| A submitter might try to... | What stops it |
|---|---|
| tell the mediator one set of confirming parties and the recipients another | the informee data is inside the view hash, and the mediator recomputes every view hash (§6.6, §10) |
| send a recipient a view that is not really part of the transaction | the spine is an inclusion proof from the view to the root hash (§9 check 1) |
| graft a subview onto a different parent | each view hash covers its subview hashes and their count (§6.6) |
| move bytes from one field to another while keeping the hash | each field hash has its own domain separator, and every field is length-prefixed |
| tell two recipients different submitter lists | the root hash covers the submitters, and every recipient recomputes it (§6.6) |
| hand a recipient a contract id it cannot check | ids derive from node seeds the view carries (§6.4, §9 check 2) |

## The canonical byte convention

Every hash in the project goes through one convention, held in `altcanton-model`'s `canon` module.
**Two implementations that disagree here compute different view hashes, and every participant then
rejects every view**, which is why there is exactly one copy ([3d §6.6][3d]).

The rules are short:

- **Variable-length values are length-prefixed** with a big-endian `u32`, so the boundary between
  two adjacent fields is committed to. A code ref writes its module and its name separately, so
  `("a", "b#c")` and `("a#b", "c")` encode differently.
- **Integers are big-endian**; a seed is written as its fixed 32 bytes with no prefix.
- **Sets are sorted before encoding.** A party list, a view's input contracts and its informees are
  sets, so the hash is a property of the set, not of the order one code path built it in.
- **Positional lists are not sorted.** A view's subview anchors line up entry by entry with its
  subview hashes, so their order is meaning.
- **Every list writes its count**, even where fixed-width entries would already delimit it, as a
  defence against an entry ever ceasing to be fixed-width.

## Domain separators

Every hash is `SHA-256(DS ‖ body)`, where `DS` is a fixed byte string naming what is being hashed,
such as `altcanton-view-core-v1` or `altcanton-root-v1`. Without separators, a core and an input
list that serialised alike would hash alike.

**A separator carries no length prefix**, so `DS ‖ body` names one domain only while no separator
is a prefix of another. The bodies are attacker-influenced and the separators are not, so the list
of constants is the whole guarantee. A unit test checks that no separator is a prefix of another,
over the eighteen in the validation crate's `hash.rs` and the party-fingerprint one, and any new
separator has to pass it.

| Group | Separators |
|---|---|
| The view tree (3d) | core, inputs, informees, anchors, view, submitters, root |
| Contract ids and seeds | `altcanton-cid-v1`, `altcanton-node-seed-v1` |
| Solana batch commitment | batch leaf, batch node, batch |
| Reassignment (piece 2c) | reassignment core, reassignment id |
| Topology (piece 3) and nullifiers (piece 4) | topology transaction, nullifier |
| Signatures (piece 5) | request, response, verdict, party; and the party-key fingerprint |

The two id and seed separators live in `altcanton-model` beside the derivations that use them, and
are not part of the prefix test.

## Node seeds and contract ids

A node's seed is `SHA-256("altcanton-node-seed-v1" ‖ parent_seed ‖ position)`, with `position` a
big-endian `u32`. The transaction seed (the 32 bytes the client supplied) is the parent of every
root action. A created contract's id hashes its own node seed with its template, its canonical
arguments, and its sorted signatories and observers ([3d §6.4][3d]).

The point is locality. An id used to depend on a transaction-wide counter that a participant
seeing one subtree could not know. Now a view carries one seed per core action, so a recipient
re-derives every id inside what it holds, and re-derives each child seed from its parent's
wherever it holds the parent. Only the topmost seed of a received subtree is taken as given, bound
by the view hash it sits inside (§9 check 2).

## The view hash

```text
view_hash  = H(DS_view ‖ H(core) ‖ H(inputs) ‖ H(informees ‖ threshold) ‖ H(anchors)
                       ‖ n ‖ subview_hash_1 ‖ … ‖ subview_hash_n)

H(core)    = H(DS_core    ‖ each core action with its node seed and parent anchor)
H(inputs)  = H(DS_inputs  ‖ the input contracts, sorted by id)
H(informees‖threshold) = H(DS_informees ‖ each party with its role, sorted ‖ threshold)
H(anchors) = H(DS_anchors ‖ each subview's anchor, in subview order)
```

**The view hash is built from four field hashes, not four fields** ([3d §6.6][3d]). Each field hash
is a leaf that a holder computes and a non-holder receives whole. So anyone can recompute a view
hash while reading only the fields they are entitled to:

- **The mediator** receives the core, inputs and anchors hashes as opaque values, with the informee
  data in the clear, which it needs anyway to aggregate. It recomputes the view hash and compares.
  That is what makes the mediator's set of expected voters the same set every recipient checks
  against, and the unanimity argument of §18.2 rests on it. The mediator still never reads view
  content.
- **A recipient** recomputes each ancestor's view hash from the spine, so check 1 is a real proof.

**The informee data is inside the hash**, together with the threshold. Check 7 recomputes a view's
informees from its content, and because the declared informees are hashed, a submitter cannot give
two recipients different declarations of one view.

**The subview hashes and their count are inside the hash**, so the view tree is a Merkle tree and
no subview can be moved under a different parent.

## The root hash

```text
root_hash = H(DS_root ‖ H(DS_submitters ‖ sorted submitters) ‖ n ‖ root_view_hash_1 ‖ … ‖ root_view_hash_n)
```

The root hash is the transaction's global identity: pending state, locks, responses and verdicts
are all keyed by it, and the participant's store records it on the `Transaction` node.

**It covers the submitters.** §6.3 lists what a view holds and the submitters are not among them;
they travel once, on the envelope. Checks 5 and 6 ask whether a party is a submitter, so they need
a submitter list they can trust. Each recipient recomputes the root hash from the submitters and
root view hashes on its envelope, so a lie about either shows up as a mismatch. The mediator gets
only the submitters' hash, which is enough to check the root and keeps names away from it.

**One signature covers the whole request.** Since piece 5, the submitting participant signs a hash
of the domain and the root hash. Because the root hash commits to every view and to the
submitters, that single signature authenticates the entire request. Responses, verdicts and
settlement notices are signed the same way, each over a hash that binds its domain ([piece 5][p5]).

## The inclusion spine

Each top view a recipient receives comes with a **spine**: for every ancestor up to the root, its
four field hashes and its full list of subview hashes. That is the whole preimage of the ancestor's
view hash, so the recipient walks outward:

```text
  here := view_hash(my top view)
  for each ancestor step, nearest first:
      require here ∈ step.subview_hashes
      here := view_hash_from_parts(step.fields, step.subview_hashes)
  require here ∈ envelope.root_view_hashes
  require root_hash(root_view_hashes, submitters) = envelope.root_hash
```

**What the spine reveals.** A recipient learns how many subviews each ancestor has, and how many
root actions the transaction has, because it receives their hashes. It learns nothing about their
content or their parties: an ancestor's informees reach it only as `informee_hash`. Canton pays the
same structural price for the same reason ([3d §6.5][3d]).

**A spine belongs to a view, not an envelope**, because two maximal views a participant receives
can have different ancestor chains.

**Nothing reads a party out of a hash.** That is why grounding (check 6) grounds a party only
against ancestor views the recipient holds in full, never against a spine step, and why a
participant cannot audit the verdict's counted responses for views it does not hold.

## The protobuf wire

`altcanton-proto` holds the protobuf messages and their codec. The confirmation messages are, in
outline ([3d §7.2][3d]):

| Message | Goes to | Carries |
|---|---|---|
| `InformeeTree` | the mediator | root hash, submitters hash, root view hashes, and per view: its hash, three opaque field hashes, informees with roles, threshold, subview hashes |
| `ViewEnvelope` | one recipient participant | root hash, submitters, root view hashes, and one `TopView` (spine plus full view) per maximal view, with signatures |
| `ConfirmationResponse` | the mediator | root hash and one approve or reject per view, signed |
| `Verdict` | each participant that took part | root hash, approve, reason, the counted responses for that recipient's views, and the rejecting view's hash only if the recipient holds it |
| `SettlementNotice` | everyone | root hash, approve, reason code only |

**A `FullView` carries no hash of its own.** Check 1 recomputes every view hash from content, so a
declared hash would be a field nothing reads. The mediator's `InformeeView` does carry one, and that
one is load-bearing, because the mediator recomputes and compares it.

### Decoding is the untrusted path

Every message decoded off the sequencer stream came from some other process, so decoding returns a
`CodecError` rather than trusting the sender. proto3 makes every field optional and cannot
constrain the length of `bytes`, so the codec enforces what the schema cannot:

- **A hash or seed must be exactly 32 bytes** and a signature exactly 64. That makes every singular
  `bytes` field self-defending: a dropped hash fails to decode rather than reading as zero.
- **A `repeated bytes` field is not self-defending**, because a dropped field decodes as an empty
  list. Only a test with a non-empty fixture catches that.
- **A required `oneof` or message must be set**, and a required-authorizer party set must be
  non-empty.
- **A reason code must be in the closed set**; the free-text detail is never parsed, because it is
  attacker-influenced.
- **Messages that could be confused carry a `kind` string.** A settlement notice and a reassignment
  envelope each start with one, and because a verdict's or view envelope's first field is a 32-byte
  hash, the short kind string can never decode as the other.

The sender of a response is not a field in the response body: the sequenced message names it, and a
second copy could disagree with it.

**One convention keeps model and wire types apart.** The model types live in the validation crate,
the generated wire types in `altcanton_proto::confirmation_proto`, and the codec between them in
`altcanton_proto::confirmation`, which imports the model's names bare and the wire's only through a
`conf::` alias. A bare-imported wire type is the mistake this prevents, since many names (`View`,
`Verdict`, `Informee`) exist on both sides.

## Further reading

- [3d design][3d]: §6.4 (seeds), §6.5 (spines), §6.6 (the view hash), §7 (the wire), §9 (checks)
- [Piece 5: keys and signatures][p5]
- [Verdict privacy design][vp], for what the narrowed verdict carries
- Source: [`canon.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-model/src/canon.rs), [`ids.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-model/src/ids.rs), [`hash.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/hash.rs), [`spine.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/spine.rs), [`confirmation.proto`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-proto/proto/confirmation.proto), [`confirmation.rs` (codec)](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-proto/src/confirmation.rs)
- [Life of a transaction](transaction-lifecycle.md)

[3d]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md
[vp]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md
[p5]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-5-party-keys-design.md

# Hashes, views and the wire

In alt-canton a hash is not a checksum. It is what lets parties who each see a different part of a transaction agree they are looking at the same transaction. The view tree is a Merkle tree, the root hash is the transaction's identity, and every check that compares one party's story with another's comes down to recomputing a hash. This page explains how the hashes are built, which attacks each choice closes, and how the wire treats every incoming byte as untrusted.

## Why hashing carries security here

Canton blinds a view by encrypting it for its informees. alt-canton blinds it by sending it only to their participants. Either way no process sees the whole transaction except the submitter that built it, so the system must stop a dishonest submitter telling different recipients different stories:

| A submitter might try to... | What stops it |
|---|---|
| tell the mediator one set of confirming parties and recipients another | the informees are inside the view hash, which the mediator recomputes |
| send a view that is not really part of the transaction | the spine is an inclusion proof from the view to the root hash |
| graft a subview onto a different parent | each view hash covers its subview hashes and their count |
| move bytes from one field to another | each field has its own domain separator, and every field is length-prefixed |
| give two recipients different submitter lists, or different ledger times | the root hash covers the submitters and the ledger time |
| hand over a contract id the recipient cannot check | ids derive from node seeds the view carries |

## The canonical bytes

Every hash goes through one byte convention, in `altcanton-model`'s `canon` module. Two implementations that disagreed would compute different view hashes, and every participant would reject every view, so there is exactly one copy. Variable-length values are length-prefixed with a big-endian `u32`; integers are big-endian; sets (party lists, inputs, informees) are sorted first; positional lists keep their order; and every list writes its count.

A payload has a canonical form of its own, in `altcanton-model`'s `value` module, because payloads can nest. The host does not know a payload's type, so the encoding is self-describing: every value starts with a tag for its kind, a record or map writes its entries sorted by key, and a payload is a record's entries without the tag. The flat kinds kept the tags they had before nesting, so a flat payload's bytes, and every id over them, did not change. Canton's own value hash is type-directed instead, which a host without types cannot do.

Every hash is `SHA-256(DS ‖ body)`, where `DS` names what is hashed, such as `altcanton-root-v2`. A separator carries no length prefix, so it names one domain only while no separator is a prefix of another. The bodies are attacker-influenced and the separators are not, so a unit test checks that rule over every separator, and a new one has to pass it.

## Node seeds and contract ids

The transaction seed is `SHA-256("altcanton-tx-seed-v1" ‖ entropy ‖ participant id ‖ client seed)`, where the entropy is 32 bytes the submitting participant draws from the operating system for each request. A node's seed is `SHA-256("altcanton-node-seed-v1" ‖ parent_seed ‖ position)`, with the transaction seed as the parent of every root. A create's salt is `SHA-256("altcanton-contract-salt-v1" ‖ node seed)`, and the contract's id is `SHA-256("altcanton-cid-v3" ‖ salt ‖ created_at ‖ package id ‖ module ‖ name ‖ canonical arguments ‖ signatories ‖ observers)`, where `created_at` is the creating transaction's ledger time in microseconds and the package id is the SHA-256 of the component that created it. The package id also enters the view hash, in the create and input contract fields. A view carries one seed per core action, so a recipient re-derives every id created inside what it holds. An input contract (one the transaction exercises or fetches) travels with its salt and creation time, so every recipient recomputes its id and refuses a mismatch: the id authenticates the contract's contents, as Canton's contract id suffix does. Only the topmost seed of a received subtree is taken as given, bound by its view hash.

## The view hash

```text
view_hash = H(DS_view ‖ H(core) ‖ H(inputs) ‖ H(informees ‖ threshold) ‖ H(anchors)
                      ‖ n ‖ subview_hash_1 ‖ … ‖ subview_hash_n)
```

**It is built from four field hashes, not four fields.** Anyone can recompute a view hash while reading only the fields they are entitled to. The mediator receives the core, inputs and anchors hashes as opaque values, with the informees in the clear, and recomputes the hash; that is what makes its set of expected voters the same set every recipient checks against, though it never reads content. A recipient recomputes each ancestor's hash from its spine.

**The informees are inside the hash**, so a submitter cannot declare different informees for one view to two recipients. **The subview hashes and their count are inside it**, so the views form a Merkle tree and no subview can move.

## The root hash

```text
root_hash = H(DS_root ‖ H(DS_submitters ‖ sorted submitters) ‖ n ‖ root_view_hash_1 ‖ … ‖ root_view_hash_n
                      ‖ ledger_time)
```

The ledger time is a fixed eight-byte big-endian count of microseconds, with no length prefix. Covering it is what makes every recipient re-run the contracts at the one time the submitter chose ([How contracts tell the time](../theory/ledger-time.md)). A reassignment runs no contract and has no ledger time, so its root hash has the same body without the time, under a separator of its own, `altcanton-reassign-root-v1`.

The root hash is the transaction's identity: pending state, locks, responses and verdicts are keyed by it, and the participant records it on its `transaction` record. It covers the submitters, which travel once on the envelope rather than in each view, so the authorization checks that ask "is this party a submitter?" read a list they can trust. Since [party keys](../pieces/party-keys.md), the submitting participant signs the synchronizer and the root hash, and that one signature authenticates the whole request.

## The inclusion spine

Each top view a recipient receives comes with a **spine**: for every ancestor up to the root, its four field hashes and all its subview hashes, which is the whole preimage of the ancestor's view hash.

```text
here := view_hash(my top view)
for each ancestor, nearest first:
    require here ∈ step.subview_hashes
    here := view_hash_from_parts(step.fields, step.subview_hashes)
require here ∈ envelope.root_view_hashes
require root_hash(root_view_hashes, submitters, ledger_time) = envelope.root_hash
```

A recipient learns how many subviews each ancestor has, and nothing of their content or parties; an ancestor's informees reach it only as a hash. Canton pays the same structural price. Because nothing reads a party out of a hash, the one edge a recipient cannot see, from a top view to its parent, is judged by Canton's gap rule (check 6), which reads no ancestor at all.

## The wire

`altcanton-proto` holds the protobuf messages and their codec.

| Message | Goes to | Carries |
|---|---|---|
| `InformeeTree` | the mediator | root hash, submitters hash, the ledger time (absent for a reassignment), and per view its hash, three opaque field hashes, informees, threshold and subview hashes |
| `ViewEnvelope` | one participant | root hash, submitters, ledger time, root view hashes, and each maximal view with its spine and signatures |
| `ConfirmationResponse` | the mediator | an approve or reject per view, signed |
| `Verdict` | each participant that took part | the outcome, and the counted responses for that participant's views, each naming the host that sent it |
| `SettlementNotice` | everyone | the root hash, the outcome and a reason code |

**Decoding is the untrusted path.** Every message off the stream came from another process, and proto3 can neither require a field nor fix a length, so the codec does: a hash or seed must be exactly 32 bytes, and a key or signature must name a known scheme and have that scheme's exact length, so a dropped hash or signature fails rather than reading as zero; a required field must be set; a payload travels as its canonical bytes and is decoded strictly, under limits on depth, size and node count; a reason code must be in the closed set, and its free text is never parsed. A `repeated bytes` field is not self-defending, since a dropped one decodes as an empty list, so only a test with a non-empty fixture catches it.

## Further reading

- [3d design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md): §6.4 seeds, §6.5 spines, §6.6 the view hash, §7 the wire
- [`canon.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-model/src/canon.rs), [`hash.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/hash.rs), [`spine.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/spine.rs), [`confirmation.proto`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-proto/proto/confirmation.proto)

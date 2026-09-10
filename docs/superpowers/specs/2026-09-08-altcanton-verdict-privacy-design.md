# Verdict Privacy Design

**Goal:** the mediator delivers each verdict only to the participants that took part in the
transaction, and tells each one only about the views it holds.
**Status:** approved 2026-09-08

**Every `§N` in this document names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. This document amends what §7.1, §10 and §11 say about the verdict, and it
closes issue #105.

## Constraints

- The toolchain is `rustc 1.97.1`, pinned in `rust-toolchain.toml` with components
  `["rustfmt", "clippy"]` and target `wasm32-wasip1`. Do not raise it.
- `Verdict` gains exactly one wire field: `optional bytes reject_view_hash = 5`, in
  `crates/altcanton-proto/proto/confirmation.proto`. Field numbers 1 to 4 keep their meanings.
- `CountedResponse` keeps all three fields: `bytes view_hash = 1`, `string party = 2`,
  `bool approve = 3`. Removing `party` deletes the check §18.4 item 4 rests on, and §19 point 15
  already refused it.
- `audit_verdict` in `crates/altcanton-participant/src/apply.rs` keeps its three checks and its
  signature `fn audit_verdict(v: &Verdict, p: &Pending) -> Result<(), ViewRejection>`. **Check 2's
  quantifier changes**, per section 5 — it skips a held view the verdict does not mention, rather
  than rejecting the transaction. Checks 1 and 3 are untouched.
- `ReasonCode` stays a closed set of 16 variants, listed in
  `crates/altcanton-validation/src/reason.rs:14`. This work adds none.
- `Envelope`, `SubmitRequest`, `SubscribeRequest` and `SequencedMessage` do not change. §7.1 calls
  `SequencedMessage` final.
- One verdict is one sequenced batch. The mediator calls `SequencerHandle::submit` once per
  verdict, whatever the recipient count, so no two recipients see the verdict at different
  sequences.
- The mediator reads topology at the request's own sequence, never a later one — it passes
  `self.seq` to every `hosts` call. **This is a rule the code follows, not a behaviour it gets:**
  `Topology::hosts` ignores its `_seq` argument today (`topology.rs:27`), and issue #110 carries
  what a topology ledger would cost. Passing the request's sequence is what makes the rule true the
  day #110 lands.
- The mediator's per-participant view selection must equal `envelope_for`'s for the same views and
  the same party set — every hash, in both directions. A selection that is merely a subset drops
  counted entries audit check 2 requires, and every transaction then rejects with
  `verdict_evidence`.
- The suite runs in the six groups `CLAUDE.md` lists, never one command. The baseline is 640 tests
  passing at `dfd4273`, in groups of 497, 83, 18, 28, 6 and 8.
- `just lint` must exit 0 at the seven pre-existing warning locations, and
  `cargo clippy -p altcanton-sync -- -D warnings` must exit 0. This work adds no location.

## Approach

**The mediator addresses each verdict and narrows its body per recipient.** It derives the
recipients from the informee tree it already holds, and gives each one the counted entries for the
views that recipient received, and no others.

§7.1 says the mediator holds no recipient list, and that is true of the code rather than of the
data. `InformeeTree.views[].informees` names a party and a role per view, and `MediatorConfig`
carries the `Topology` that maps a party to its participant. That is the same computation
`altcanton_participant::request::confirmation_request` runs at `request.rs:143-150` to address the view
envelopes, so the mediator's recipient set equals the submitter's by construction on an honest
submission.

**What it costs.** A verdict costs one encode per recipient where it cost one per transaction, and
audit check 1 narrows to the reader's own views. Both are priced in "Open questions and accepted
gaps" below.

**What makes the narrowing safe for §11.** `audit_verdict`'s check 2 quantifies over
`Pending::confirming_by_view`, which holds only the views this participant received. Check 3
quantifies over `Pending::sent`, its own answers. Neither ever reads a counted entry for a view the
reader does not hold, so neither loses anything. Only check 1 — no counted entry rejects while the
verdict approves — reads the whole list today.

### Considered and rejected

- **Address the verdict but send every recipient the same full `counted` list.** It stops a
  participant with no part in the transaction learning anything, and it needs one encode per
  verdict rather than per recipient. It leaves the larger half of the leak standing: an informee of
  one view still reads which parties confirmed every other view of the transaction, which is
  exactly what §6.5's addressing withholds. Rejected by the pilot on 2026-09-08.
- **Replace the party name with an approve count per view.** `CountedResponse` would carry
  `{view_hash, approvals}` and the verdict could keep broadcasting. This is §19 point 15's deferred
  hardening, and it deletes the own-answer check: a participant could no longer tell whether the
  mediator dropped or altered its own response, which §18.4 item 4 rests on. Issue #105 calls it
  the weak option. Rejected by the pilot on 2026-09-08.
- **Strip every participant-authored `reason.detail` before the verdict goes out.** One line in
  `settle`, no new wire field, and every recipient still learns the category because §7.2's code
  set is closed. It costs the submitting client the free text that says which action or contract
  failed, and only the rejecting participant's own log would still hold it. Rejected by the pilot
  on 2026-09-08 in favour of the per-recipient gate below.
- **Rewrite the detail strings at each source**, so `grounding.rs:185` stops naming the party and
  `checks.rs:192` stops printing the two informee maps. It is the narrowest change and it leaves
  the class open: every future detail string has to remember the rule, and no test can pin a rule
  that lives in a habit. The same argument closed this option when issue #74 raised it.
- **Give the participant its own deadline, so a verdict that never arrives releases its locks.**
  §19 point 17 refused it, with the reason that releasing on a local deadline costs the guarantee
  that an approved transaction is written: a verdict arriving after the release would have to be
  ignored. This design does not reopen it.

## Design

### 1. The aggregator builds a recipient map

`Aggregator::start` (`crates/altcanton-sync/src/mediator.rs`) already walks `tree.views` to build
`confirming`. It gains a second map:

```rust
/// Per participant, every view hash that participant received. Not the views it
/// is an informee of: `collect_tops` sends a maximal view with its whole
/// subtree, so a recipient holds subviews it is no informee of.
recipients: BTreeMap<String, BTreeSet<Hash>>,
```

**`Aggregator::start` must gain a `&Topology` parameter to build it.** Its signature at
`mediator.rs:229` is `start(node, tree, seq, offset, now, backstop)` and carries no topology today;
`on_response` is the only method that takes one. The new signature is:

```rust
pub fn start(node: impl Into<String>, tree: &InformeeTree, topo: &Topology, seq: u64,
    offset: u64, now: u64, backstop: u64) -> Aggregator
```

Three call sites move: `mediator.rs:516`, which passes `&cfg.parties`; `mediator_events.rs:129`;
and the `agg()` helper at `mediator_aggregation.rs:61`, which 21 tests in that file call and which
has no topology of its own to pass. Giving `agg()` a fixture topology is part of the work.

It is built in two steps, and both mirror what the submitter already does.

**Step one, each participant's parties.** For every informee of every view in the tree,
`topo.hosts(&inf.party, seq)` names its participant. This is `request.rs:143-150`'s grouping, with one
difference worth naming rather than glossing: **the submitter reads topology at sequence 0** and
the mediator reads the request's own sequence. `hosts` ignores the argument today
(`topology.rs:27`), so the two agree; issue #110 is where they stop agreeing. **A party the map
cannot place is skipped, with one warning.** The warning says the mediator's map and the
submitter's disagree, which is the fault worth reporting. That warning is reachable in production,
not merely defensive: `check_tree`'s check 4 hosts-checks confirming parties alone, so an
unplaceable *plain* informee passes every check and arrives here.

**An earlier revision said "no participant hosts it, so the skip strands nobody", and that reason
is wrong.** It reads only the mediator's map. The *submitter's* map may have placed the party, in
which case some participant did receive the view, recorded a `Pending`, and now receives no
verdict. What the skip leaves behind is at least the `Pending` entry this document already accepts
under "Open questions and accepted gaps", reached by a second route.

**It may also leave a contract lock, and this document twice said it could not.** The reason given
was that a view surviving check 7 and locking a contract names a party its holder hosts.
`consumed_and_held` (`altcanton-validation::locks`) does not support that: it keeps a consumed
contract when the participant's *store* holds it — `contract_info(&id).status != Unknown` — with no
reference to hosted parties or to informee role. **The claim is retracted rather than reversed:**
nothing has measured whether the lock actually strands, and issue #117 carries that measurement as
its first task. The same correction applies to the paragraph "For a dishonest submitter the weaker
half still holds", whose second sentence rests on the same inference.

**Do not use `Topology::parties_of` here.** It returns every party the map assigns a participant
(`topology.rs:70`), not the ones this transaction names. The two give the same `meets` result, and
step one is still the set to use: it is what `request.rs` builds, so production and the agreement
test then read the same input.

**Step two, each participant's views.** Walk the tree from `root_view_hashes`. A view whose
informee list meets that participant's parties contributes its own hash and every hash in its
subtree, and the walk stops descending there. A view that does not meet them contributes nothing,
and the walk descends into its subviews. This is `collect_tops`
(`crates/altcanton-validation/src/spine.rs:92`) expressed over the informee tree.

**Step two is a second implementation of §6.5's selection, and that is the risk this section
carries.** `envelope_for` decides what a recipient receives, and this walk decides what the verdict
tells it about. The two must agree exactly: a mediator that selects fewer views drops counted
entries audit check 2 requires, and **every transaction then rejects with `verdict_evidence`**. The
disposition is a test that runs both over the same views and asserts the same hash set, listed
under Testing. Sharing one function is not available: `envelope_for` takes `&[View]` and the
mediator holds an `InformeeTree`, which is the whole point of §4's fourth rule.

**The walk reaches every view the aggregation awaits, and check 3 is why.** `confirming` and
`awaited` are built over `tree.views`, all of them; `recipients` is built by walking down from
`root_view_hashes`. The two cover the same views only if no view in the tree is unreachable from a
root. `check_tree`'s check 3 refuses a tree whose declared roots are not exactly the views nobody
claims, so an orphan is rejected outright. Every other view is claimed, check 2 gives it at most
one parent, and following parents upward terminates at an unclaimed view unless the claims form a
cycle. **A cycle is a hash cycle**, because check 1 recomputes each view's hash from its own
`subview_hashes`, so a view would have to commit to a hash that commits to it. Nothing checks
acyclicity, and nothing needs to.

**Plain informees must be in this map.** `ApplyState::on_envelope`
(`crates/altcanton-participant/src/apply.rs:72`) records a `Pending` and calls `locks.take` for any
envelope it validates, whether or not it hosts a confirming party of any view in it. `meets`
(`spine.rs:66`) tests every informee regardless of role, so mirroring it keeps plain informees in;
a map built from `confirming` alone would leave a plain informee's participant holding its
`Pending` for ever.

### 2. The verdict goes out addressed, one body per recipient

`settle_finished` reads the settled aggregator's verdict and its recipient map, and hands both to a
new `submit_addressed_verdict`. That function builds one envelope per recipient and submits them as
one batch:

```rust
async fn submit_addressed_verdict(handle: &SequencerHandle, cfg: &MediatorConfig,
    verdict: &Verdict, recipients: &BTreeMap<String, BTreeSet<Hash>>)
{
    let envelopes = recipients.iter().map(|(participant, views)| {
        Envelope::to(vec![participant.clone()],
            encode_verdict_bytes(&narrow(verdict, views)))
    }).collect();
    handle.submit(cfg.mediator.clone(), envelopes).await;
}
```

`narrow` is the whole of the privacy rule, and it is one function so that one test can quantify
over it:

```rust
fn narrow(v: &Verdict, views: &BTreeSet<Hash>) -> Verdict {
    Verdict {
        root_hash: v.root_hash,
        approve: v.approve,
        reason: v.reason.as_ref().map(|r| ViewRejection::new(
            r.code,
            match v.reject_view_hash {
                Some(h) if views.contains(&h) => r.detail.clone(),
                Some(_) => String::new(),
                None => r.detail.clone(),
            })),
        counted: v.counted.iter().filter(|c| views.contains(&c.view_hash)).cloned().collect(),
        // **Gated by the same test as the detail, and the hash is not opaque.**
        // `AncestorStep` carries `pub subview_hashes: Vec<Hash>` (`spine.rs:23`),
        // every child of that ancestor, so a recipient holding a middle view
        // already sees its siblings' hashes. An ungated field would name which
        // withheld sibling failed — the exact question §6.5 exists to refuse.
        // Nothing on the recipient side reads it, so gating costs nothing.
        reject_view_hash: v.reject_view_hash.filter(|h| views.contains(h)),
    }
}
```

**`submit_verdict` stays, and broadcasts.** `handle_payload`'s `check_tree` arm becomes its only
caller. That verdict carries `counted: Vec::new()` and a mediator-authored detail, and
`no_check_tree_rejection_names_a_party` pins that no arm of `check_tree` names a party. So it leaks
nothing, and broadcasting it is what keeps a recipient of a rejected tree from waiting for a
verdict addressed by an informee list the submitter authored and `check_tree` refused.

**One `submit` per verdict, whatever the recipient count.** Two recipients reading the verdict at
different sequences would break §11's watermark, which is why the batch is built and submitted
whole.

### 3. `Verdict` gains the rejecting view's hash

```proto
message Verdict { bytes root_hash = 1; bool approve = 2; RejectReason reason = 3;
                  repeated CountedResponse counted = 4;
                  optional bytes reject_view_hash = 5; }
```

The model type in `crates/altcanton-validation/src/confirmation.rs` gains
`pub reject_view_hash: Option<Hash>`. `Aggregator::settle` takes it beside the reason, and
`on_response` passes the rejecting entry's `view_hash` at `mediator.rs:330`.

**A mediator-authored rejection carries none.** `on_sequence` and `on_clock` settle a `Timeout`
with `None`, and the `check_tree` path never reaches `settle`. So `narrow`'s `None` arm keeps the
detail, and that is safe because §10's rule already forbids a mediator-authored detail from naming
a party.

The codec follows the shape `reason` already has:

```rust
// encode
reject_view_hash: v.reject_view_hash.map(h),
// decode
reject_view_hash: p.reject_view_hash.as_ref().map(|b| hash_of(b)).transpose()?,
```

`optional bytes` rather than plain `bytes`, because an approve verdict has no rejecting view, and
`hash_of` refuses anything that is not 32 bytes.

**This is measured, not assumed.** No scalar field in the repository's four `.proto` files used the
`optional` keyword before, so the generated shape was an assertion. Adding the field to
`confirmation.proto` and building `altcanton-proto` at `462f19b`, under prost 0.14 with the
vendored protoc, generated:

```rust
#[prost(bytes = "vec", optional, tag = "5")]
pub reject_view_hash: ::core::option::Option<::prost::alloc::vec::Vec<u8>>,
```

The probe was reverted. Measured 2026-09-08 on Darwin 25.5.0 arm64.

### 4. Nothing changes in `audit_verdict`

Checks 2 and 3 already quantify over what the recipient holds. Check 1 narrows to the same set,
which is where §19 point 15's accept already puts the reader's knowledge of a view it does not
hold. The function, its signature and its three rejection details stay as they are.

`run.rs`'s verdict arm does not change either. It decodes a verdict, calls `on_verdict`, and logs
`reason = %r.detail` — which is now empty for a recipient that does not hold the rejecting view,
and unchanged for one that does.

### 5. Check 2 skips a held view the verdict does not mention

**The narrowing couples two configurations that nothing keeps in step, and without this section a
single wrong line diverges the ledger.**

Check 2 quantifies over `Pending::confirming_by_view`, which `apply.rs:136` fills from the envelope
the **submitter** addressed. The narrowed `counted` covers `recipients[P]`, which the **mediator**
computes. Three party maps exist and no two are compared for a third party's row: the participant's
own `--parties` (`config.rs:102`), the synchronizer's `--party-map` (`altcanton-sync/src/config.rs:49`),
and the submitter's `--party-map`, read only at `request.rs:146`.

`service.rs:64` closes one half of this. A participant that can take a lock has `--store-uri`, which
`config.rs:110` refuses without `--parties`, and `service.rs:64` then refuses its subscription
unless that set equals `parties_of(subscriber)` under the synchronizer's map. **So a participant's
own row is proved at subscribe time.** Nothing proves a submitter's row for someone else's party.

A submitter holding `carol=p1` while the synchronizer holds `carol=p2` therefore sends p1 an
envelope carrying carol's views. p1 subscribed legitimately for alice, so no guard fires;
`apply.rs:136` records carol's views in `confirming_by_view` unconditionally, before the
`mine.is_empty()` skip. Check 2 then demands counted entries the mediator credited to p2, and p1
rejects the whole transaction — including alice's views, which were never in question. p2 and every
other participant commit. **The divergence is permanent and the reason code says
`verdict_evidence`.**

**The fix, chosen by the pilot on 2026-09-08.** Check 2 skips a held view the verdict does not
mention, warns, and drops that view from `passed`:

```rust
    for (view_hash, parties) in &p.confirming_by_view {
        if !v.counted.iter().any(|c| c.view_hash == *view_hash) {
            // The verdict credits this participant with no such view. It was
            // sent a view the mediator did not address to it, which means two
            // party maps disagree. One view is lost, not the transaction.
            omitted.push(*view_hash);
            continue;
        }
        for party in parties { /* unchanged */ }
    }
```

The omitted views reach `Settled` so the apply loop writes one warning each, and every top holding
one is dropped from `passed` exactly as a locally discarded view is.

**Check 3 does not get the same exception, and the asymmetry is the point.** A view this
participant answered for cannot be uncredited because two party maps disagree: it answers only
where it hosts a confirming party of that view, `run.rs` declares that set on subscribe, and
`service.rs` refuses the subscription unless the set equals the synchronizer's map for this node —
the same map the mediator builds `recipients` from. So the only cause of an uncredited *answered*
view is a mediator that dropped one it should have credited, and §18.4 item 4's own-answer check
exists for exactly that. Extending the skip to check 3 would delete the detector for the easier
attack, which is dropping every entry for a view rather than altering one. **The pilot settled this
on 2026-09-09**, against a review pass that proposed the extension. Issue #110 is where it needs
re-reading: once topology is a ledger, the subscribe guard's sequence 0 and the mediator's request
sequence can disagree, and a benign cause reappears.

**What this costs, stated plainly.** Check 2 stops being a total quantifier. A mediator that
silently drops a whole view from one recipient's map is no longer *rejected* by that recipient; it
is warned about. The warning is the only detector, so it needs a test of its own, listed under
Testing. **The pilot accepted that trade on 2026-09-08**, against the alternative of a
misconfigured line diverging the ledger silently.

### The claim this design rests on

**An addressed verdict reaches every participant that holds a lock for that root, and tells it
about every view it holds.**

**For an honest submitter with a matching map it is true by construction.** Section 1 runs the
submitter's own two computations over the same data: `request.rs:143-150`'s party grouping, then
`collect_tops`'s selection. The submitter runs them over `&[View]` and the mediator over the
informee tree built from those same views, so the two produce the same map.

**Both computations also read a `Topology`, and that is a third input this section used to omit.**
They agree because `service.rs:64` refuses a subscription whose declared parties differ from the
synchronizer's map for that subscriber, and `config.rs:110` makes a locking participant declare
them. That guard covers a participant's own row and nothing else, which is why section 5 exists.
The agreement test under Testing builds both sides from one `Topology` value, so it pins the
selection rule and **cannot** exercise this assumption.

**For a dishonest submitter the weaker half still holds.** A submitter can send a participant an
envelope whose views name no party of its own. That participant records a `Pending` and receives no
verdict.

**An earlier revision said "it holds no contract lock", and that claim is retracted.** Its argument
was that a participant locks only through `consumed_and_held`, only for a top all of whose views
passed, and that check 7 (`crates/altcanton-validation/src/checks.rs:139`) recomputes the informee
set — so a consumed contract's stakeholders are informees of the consuming view, and a view that
locks a contract therefore names a party that participant hosts. **`consumed_and_held` does not
read parties at all.** It keeps a consumed contract when this participant's *store* holds it
(`contract_info(&id).status != Unknown`), regardless of which parties the participant hosts or what
role they take. The step from "the store holds it" to "this participant hosts a stakeholder of it"
is the one that has to be argued, and no test establishes it. Issue #117 carries the measurement.
Until it is taken, treat the residue as a `Pending` entry **and possibly a lock**.

**The tree the mediator holds is the tree the recipient validated.** Check 1 grounds the received
view's hash to the transaction's root hash along its spine; `check_tree`'s checks 2 and 3 make the
tree the transitive closure under `root_view_hashes`, and its root hash the hash of those roots and
the submitters. A view hash commits to `informee_hash(informees, threshold)`, so the tree's
informee list for a given view hash is the one the recipient validated. Without this the two
computations above would run over different informee lists and could disagree.

### Error handling

- **An unplaceable informee** is skipped with one warning naming the view hash and the sequence,
  and never the party. It is the mediator's own detail, so §10's rule applies to it.
- **An empty recipient map** cannot occur after `check_tree`: check 4 rejects a view with no
  confirming party, and every confirming party must be hosted at the request's sequence. The code
  still submits an empty batch rather than panicking, and writes one warning.
- **A malformed tree** takes the broadcast path unchanged, as section 2 says.

## Testing

Every count below is a claim to measure, not to assume. The suite runs in the six groups
`CLAUDE.md` lists.

**New tests.**

1. `crates/altcanton-sync/tests/mediator_service.rs` — a participant hosting no informee party
   receives no verdict envelope. It subscribes under a third name, and reads its stream to the end
   of the transaction.
2. `crates/altcanton-sync/tests/mediator_service.rs` — a tree with two root views held by different
   participants. The recipient of root A receives counted entries for A's subtree alone, and none
   naming a party of root B.
3. `crates/altcanton-sync/tests/mediator_service.rs` — a recipient of a maximal view receives the
   counted entries for a subview it holds and is **no** informee of. This is the case section 1's
   first draft got wrong, and without it the agreement test below is the only guard.
4. `crates/altcanton-sync/tests/mediator_service.rs` — a reject verdict's detail reaches a
   recipient holding the rejecting view in full, and reaches a second recipient as an empty string
   with the same `reason.code`.
5. `crates/altcanton-sync/tests/mediator_aggregation.rs` — `settle` records the rejecting entry's
   view hash, and a timeout settles with `reject_view_hash: None`.
6. **The agreement test**, in `crates/altcanton-sync/tests/mediator_aggregation.rs`. Over a tree of
   at least three levels whose informees differ per level, and for every participant in it, the
   aggregator's `recipients[P]` equals the hashes of every view in
   `envelope_for(views, submitters, S)`, where `S` is the set `request.rs:143-150` builds for `P` — the
   informee parties this transaction names that topology hosts on `P`, **not** `parties_of(P)`.
   This is the disposition for section 1's duplicated selection, and it is the test that fails when
   either side moves.
7. `crates/altcanton-sync/tests/` — a narrowed verdict passes `audit_verdict` for the recipient it
   was narrowed to. It catches a `narrow` that dropped an entry check 2 or check 3 needs.
8. `crates/altcanton-sync/tests/` — a plain informee's participant is a recipient and settles on the
   addressed verdict. It is the test the fifth sabotage below must turn red.

**Tests 7 and 8 live in `altcanton-sync`, not in `two_phase.rs`, and the reason is cost.**
`altcanton-participant` runs as its own suite group at `--test-threads=1` behind Docker, so a test
added there is slower to run than the same test in `altcanton-sync`. **An earlier revision gave a
dependency cycle as the reason. That was false:** `altcanton-participant/Cargo.toml` already
dev-depends on `altcanton-sync`, five of its test files use it, and cargo permits dev-dependency
edges in both directions. `Pending`'s fields are all `pub`, so such a test builds one directly
rather than driving a participant.

**A plain informee needs no new fixture.** `Role::Plain` appears in no test under
`crates/altcanton-participant`, but `decompose` produces one from `disclosure`'s `Reveal`: its
choice observer is a plain informee of the core view and no informee of the subview.
`two_phase.rs`'s own header records that, and two of its tests already turn on it.
9. `crates/altcanton-sync/tests/mediator_service.rs` — a subscriber hosting no party of the
   transaction receives the `check_tree` rejection verdict. **The two tests that read one today
   both subscribe as `p1` and submit as `p1`**, so addressing that verdict to its submitter would
   leave both green, and section 2's broadcast decision is untested without this.
10. `crates/altcanton-sync/tests/mediator_service.rs` — two recipients read the same verdict at the
    same sequence. Nothing else pins "one verdict is one sequenced batch": a loop of one `submit`
    per recipient satisfies every other test here.
11. `crates/altcanton-sync/tests/mediator_service.rs` — a recipient that did not receive the
    rejecting view reads `reject_view_hash: None`, and one that did reads `Some`. Without it
    `narrow` could drop the field or pass it through ungated and nothing would notice.
12. A new events file under `crates/altcanton-sync/tests/` — an unhosted plain informee draws one
    warning carrying `node`, `seq` and `view_hash` and **not** the party, and adds no key to
    `recipients()`. One test to the file, because it sets `set_global_default`.
13. `crates/altcanton-participant/tests/two_phase.rs` — check 2 skips a view the verdict omits,
    warns, and applies the rest. This is section 5's only detector, so it is the test that stops the
    accept being a silence.
14. `crates/altcanton-proto/tests/confirmation_wire.rs` — a `Verdict` round trip whose
   `reject_view_hash` is `Some`, beside the existing `None` fixture. **Both states, per the fixture
   rule in `CLAUDE.md`:** a `None`-only fixture is what a dropped field decodes to, so it proves
   nothing about the field.

**A test that must be re-pointed, not merely kept.**
`a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting`
(`crates/altcanton-sync/tests/mediator_service.rs:318`) watches under the subscriber name
`"watcher"` and asserts that no verdict arrives. `"watcher"` hosts no party, so after this change
it would see no verdict whether the mediator produced one or not, and the assertion would pass for
the wrong reason. **Re-point it at `p1`**, which hosts alice and therefore receives an addressed
verdict when one exists. The other six tests in that file already subscribe as `p1`.

**Sabotage, each run and each red count recorded.**

- Replace `submit_addressed_verdict` with a broadcast: test 1 goes red.
- Delete `narrow`'s `counted` filter: test 2 goes red.
- Stop the recipient walk at the maximal view, adding no subtree: tests 3, 6 and 7 go red. **Three
  reds, and each one for a different reason** — the narrowing, the agreement with `envelope_for`,
  and the audit that consumes the result.
- Delete `narrow`'s detail gate: test 4 goes red.
- Build `recipients` from confirming informees alone: test 8 goes red.
- Re-point `a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting` at `p1` and then
  broadcast every verdict: it must go red, which is what proves the re-pointing restored its grip.

**A passing state.** Six groups green with the counts stated at the commit they were measured at,
`just lint` at seven warning locations, `cargo clippy -p altcanton-sync -- -D warnings` at 0, and
the `just sabotage` table byte-identical, since nothing here calls `create_args` or
`exercise_args`. The Layer 3 demo runs end to end with a verdict per transaction.

## Open questions and accepted gaps

- **Audit check 1 narrows to the reader's own views, and this is a new accept.** A counted entry
  that rejects under an approving verdict is detectable only for a view the reader received. **§19
  point 15 does not already cover it**, and an earlier revision of this document wrongly said it
  did: that point accepts a *fabricated approve* for a view the reader does not hold, which is a
  different message. This accepts a *visible rejection* the reader can no longer see. The two are
  neighbours, not the same gap. **Accepted by the pilot on 2026-09-08.**
- **A participant sent an envelope naming no party of its own is addressed no verdict.** This
  accept is **withdrawn**, and the reason is the retraction above: it rested on the claim that such
  a participant holds no contract lock, and `consumed_and_held` does not read parties at all. Issue
  #117 measured the lock and it strands, because `ApplyState::on_verdict` was the only caller of
  `LockRegistry::release` and that registry has no expiry. A disagreeing `--party-map` line is
  enough to reach the shape, so a dishonest submitter is not needed either. §7.1's **settlement
  notice** closes it: the mediator broadcasts `SettlementNotice { root_hash, approve, reason_code }`
  in the same sequenced batch as the addressed verdicts, and a node holding a `Pending` no verdict
  was addressed to drops that entry, releases its locks, writes nothing, and answers its own client
  off the notice's two outcome fields. `run.rs` handles every verdict in a batch before any notice,
  or a notice would drop the `Pending` the verdict beside it is about to read.
- **A verdict costs one encode per recipient.** The recipient count is bounded by the participants
  hosting an informee of the transaction. No budget is set, and none is measured today.
  **Accepted by the pilot on 2026-09-08.**
- **The mediator's own log still carries the full detail**, including a party name from
  `grounding.rs:185` and an informee map from `checks.rs:192`. §5 makes the party map the
  mediator's own, so its log discloses to its operator nothing the mediator was not already
  trusted with. **Accepted by the pilot on 2026-09-08.** Nothing in this design changes it.
- **#106 follows this, and its cost side has now changed.** A per-view expected count would travel
  in an addressed, narrowed body rather than a broadcast, so its price is lower than #106 states.
  #106 must be re-read against this document before it is scoped. **This document owes #106 a
  comment saying so**, and posting it is part of the work.
- **Issue #105's own option 1 asked what a participant does when it receives no verdict.** This
  design answers it by construction rather than by mechanism: the mediator's recipient map is the
  submitter's own addressing, recomputed. Test 6 is that answer's only guard, and it guards an
  equality between two implementations rather than proving either correct. §18's obligations are
  the precedent for saying so rather than for claiming more.

# alt-canton and Canton

alt-canton re-implements the [Canton](https://docs.canton.network) ledger model. It is not a fork, a
client or a plug-in, and it does not interoperate with a Canton network. This page says what it
keeps from Canton, what it changes on purpose, and what it does not have. Read it before the
other chapters if you already know Canton.

## What stays the same

alt-canton follows Canton by default wherever Canton has a precedent, and says where it departs. Where its logic derives from Canton's,
the code names the Canton file, the symbol and the date it was read. The concepts below mean the
same thing in both systems.

| Concept | In both systems |
|---|---|
| [Ledger model](ledger-model.md) | A transaction is a tree of create, exercise and fetch actions. It must be consistent (no contract used after it is archived) and authorized (every action has the consent of the parties it binds). |
| Privacy | Each party sees only its projection of the ledger: the actions it is an informee of, and their consequences; who is an informee depends on the kind of action ([Informees](ledger-model.md#informees-witnesses-and-divulgence)). No node holds the whole ledger. |
| [Confirmation protocol](../architecture/transaction-lifecycle.md) | The submitting participant splits a transaction into views. A sequencer orders and delivers each view only to the participants that host its informees. The confirming participants re-run each view's action and vote, and a mediator turns the votes into one verdict. |
| [Topology](../pieces/topology.md) | Each synchronizer keeps an ordered ledger of topology transactions: which members exist, which participant hosts which party with which permission, which keys a party signs with, and which packages each participant has vetted (agreed to run). |
| [Several synchronizers](../pieces/several-synchronizers.md) | A participant connects to several. A transaction runs on one, chosen by a router. A contract moves between them by [reassignment](../pieces/reassignment.md), an unassignment followed by an assignment. |
| [Multi-host and external parties](../pieces/multi-host-parties.md) | A party can be hosted on several participants and confirm through a threshold of them. An [external party](../pieces/party-keys.md) holds its own key and signs its own transactions through prepare and execute. |
| [Ledger time](../theory/ledger-time.md) | The submitter picks a ledger time before the code runs, the sequencer stamps a record time, and confirmers check that the two lie within a tolerance and that no input was created after the ledger time. |
| Ledger API | A participant serves [reads](../pieces/read-api.md), [users and rights](../pieces/authentication.md), [parties](../pieces/party-allocation.md), [packages](../pieces/package-upload.md) and [pruning](../pieces/pruning.md) in the shapes of Canton's Ledger API v2 and, for pruning's safe-offset and no-wait calls, its Admin API, under the same service and call names where one exists. A party can use a contract it does not see through [explicit disclosure](../pieces/explicit-disclosure.md). |
| Integrity checks | Participants exchange [ACS commitments](../pieces/acs-commitments.md) (signed digests of the contracts they share) to detect a fork, and pruning waits for them. |
| Contract language features | Templates with signatories, observers and choices; [interfaces](../pieces/interfaces.md); the first stages of [smart contract upgrading](../pieces/upgrading.md), with Canton's upgrade compatibility rules checked at vetting. |

## What we changed on purpose

| | Canton | alt-canton | Why |
|---|---|---|---|
| Implementation language | Scala on the JVM | Rust | One language for the nodes, the contracts, the clients and the Solana program. |
| Contract language | Daml, compiled to Daml-LF and run by the Daml engine | Rust, compiled to a WebAssembly component and run by Wasmtime | Digital Asset's [Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf) argues for WebAssembly; we wanted to see the ledger model with WebAssembly as its only runtime. [Smart contracts in WASM](contracts.md) explains it. |
| Package identity | The hash of a Daml-LF archive | The SHA-256 of a component's bytes, tied to a [source bundle](contracts.md#which-build-created-a-contract) that rebuilds to exactly those bytes | A Rust build is not deterministic by default, so we pinned the recipe and made it so. |
| Participant store | Relational tables in PostgreSQL | A [graph in SurrealDB](graph-store.md) | The ledger is an event graph, and storing it as one makes the model's questions graph queries. |
| Where in-flight conflicts are caught | At each participant, after ordering | First at the ordering layer, which [refuses a second consumer](../pieces/order-time-conflicts.md) of a contract already locked, then again at each participant | The submitter declares a hash of each contract it consumes (a [nullifier](../reference/glossary.md)), so the orderer can compare them without seeing any contract. |
| Ordering | A sequencer, centralized or BFT | A gRPC sequencer, or an [Anchor program on Solana](../pieces/solana-ordering.md) that every node reads for itself | To test the ledger model on a public chain as its ordering layer. |
| Contract ids | A discriminator plus a suffix that authenticates the contents | One SHA-256 over a salt, the creation time, the package, the template, the arguments and the stakeholders | One hash serves both purposes; [Hashes, views and the wire](../architecture/hashing.md) has the details. |
| Name of an ordering authority | Synchronizer (called a domain before Canton 3) | Synchronizer in the book; the code says `domain` in flags and types, such as `--domain` and `DomainId`; the `altcanton-sync` node runs one synchronizer | The code predates Canton 3's renaming. |

## What alt-canton does not have

alt-canton is a proof of concept for studying the ledger model. These parts of Canton are missing,
and each feature chapter's "Limits" section names the smaller gaps.

- **No Daml.** No Daml compiler, no Daml-LF, no Daml Script, and no code generator for clients in
  other languages. A Rust client imports the contract's own crate instead.
- **No contract keys.** They are left out of the ledger model. Canton 3 has non-unique contract
  keys again, from Daml-LF 2.3.
- **No encryption of views.** Canton encrypts each view for its recipients, so its sequencer
  orders what it cannot read. Here TLS protects only the connection: the synchronizer reads every
  envelope it orders, and since members do not yet authenticate to it (issue
  [#387](https://github.com/gyorgybalazsi/alt-canton/issues/387)), anyone who reaches it can
  subscribe as a member and read that member's views.
- **No BFT ordering and no mediator groups.** One sequencer and one mediator serve each
  synchronizer.
- **A simpler topology.** No namespaces, delegations or proposals: each synchronizer has one
  topology key, and owners co-sign their own mappings. No topology change delay, and topology
  transactions are never pruned.
- **No command completion stream.** One `Submission` service carries submission, submit-and-wait
  and the external party's prepare and execute, where Canton splits them across its command
  submission, command and interactive submission services; a client learns a command's outcome
  from its answer or by waiting for its transaction, not from a completion stream.
- **No traffic control, party replication or onboarding from a snapshot.** A participant cannot
  join a gRPC synchronizer that is already running, and a party cannot gain hosts after it is
  created.
- **No JSON Ledger API, PQS or Canton Network services.** There is no Global Synchronizer, no
  Canton Coin and no Splice.
- **Not production software.** It is not audited, and it has not been benchmarked against Canton.

## Where to read more

- [The Canton ledger model](ledger-model.md) explains the model as alt-canton implements it.
- [Life of a transaction](../architecture/transaction-lifecycle.md) follows one request through
  the confirmation protocol, with every check a recipient runs.
- Each feature chapter has a "Compared with Canton" section, with the Canton revision we read.
- [Canton's own documentation](https://docs.canton.network) is the authority on Canton.

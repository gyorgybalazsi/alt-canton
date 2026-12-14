# Glossary

The terms this book uses, in alphabetical order. Most come from the Canton ledger model; where alt-canton uses a term in its own sense, the entry says so.

**Abstain.** A participant's answer to a reassignment it is not entitled to judge. Only participants that host a stakeholder on both synchronizers vote; the rest abstain. See [Reassignment](../pieces/reassignment.md).

**ACS (active contract set).** The contracts active at an offset, as one participant stores them for its parties. The [read API](../pieces/read-api.md) serves it at any offset the participant has not pruned.

**ACS commitment.** A signed digest of the contracts two participants share, exchanged once per period of record time. A mismatch shows that their stores have diverged. See [ACS commitments](../pieces/acs-commitments.md). [Pruning](../pieces/pruning.md) waits until every counter-participant's commitment matches, except those on the no-wait list. Canton's term and mechanism.

**Action.** One node of a transaction tree: a create, an exercise (consuming or non-consuming) or a fetch. See [The Canton ledger model](../concepts/ledger-model.md).

**Agreement text.** An optional text a template states, after Daml's `agreement` clause, saying in words what the signatories agree to. The host evaluates it on every create, so a failing one rejects the create, but records nothing; any holder of the contract can recompute it. See [Smart contracts in WASM](../concepts/contracts.md).

**Choice.** An operation a template defines on its contracts, run by the parties listed as its controllers. Exercising a consuming choice archives the contract. Every template has an implicit consuming choice, `Archive`, controlled by its signatories.

**Command id, change.** A client names each request with a command id. A change is a command id together with the set of parties the request acts as. The submitting participant refuses a change that is already in flight, or that was accepted within the deduplication window, seven days by default, so a resent command cannot commit twice.

**Confirmation.** A participant's response to a request: it approves or rejects each view it was sent, for the parties it hosts. The mediator aggregates the responses into a verdict.

**Contract.** An instance of a template, created by a transaction and identified by a contract id derived from its contents. It is active until a consuming exercise archives it.

**Domain.** The code's name for a *synchronizer* (`--domain`, `DomainId`, `domain` fields), the word Canton used before version 3. The book says synchronizer.

**Envelope.** One addressed piece of a request: the payload for a set of recipients. The synchronizer orders envelopes and delivers each only to its recipients.

**Explicit disclosure.** Using a contract the submitting party does not see, from a copy of it that a stakeholder shared. The participant checks the copy's id against its contents and stores nothing of it. See [Using a contract you do not see](../pieces/explicit-disclosure.md).

**External party.** A party that holds its own signing key and signs its own requests through a wallet, rather than letting its hosting participant sign for it. See [Party keys and signing](../pieces/party-keys.md).

**Fingerprint.** A hash of a public key. A party id has the form `name::fingerprint`, naming the key that created the party.

**Hosting.** The topology fact that a participant hosts a party: it validates and stores what that party sees, and confirms on its behalf.

**Informee.** A party entitled to learn about an action. The rules per action kind are in [The Canton ledger model](../concepts/ledger-model.md#informees-witnesses-and-divulgence).

**Input contract.** A contract a transaction exercises or fetches without creating it. Every view carries a copy of each input contract it uses, and every recipient recomputes the copy's id.

**Interface.** A set of choices and a view that several templates implement, so a client or another contract can use any of them alike, as Daml's interfaces do. In alt-canton an interface is a module of its own. See [Interfaces](../pieces/interfaces.md).

**Ledger offset.** A participant's own position across all the synchronizers it reads, raised by one for every transaction or reassignment half it applies. It is the offset the [read API](../pieces/read-api.md) serves, as a Canton participant's Ledger API offset is, and different participants give one transaction different ledger offsets.

**Ledger time.** The time a transaction's contracts read. The submitting participant picks it before it interprets the commands and binds it into the root hash. Every confirmer re-runs the contracts at the same time, and checks that it lies within the synchronizer's tolerance of the record time, 60 s by default. See [How contracts tell the time](../theory/ledger-time.md).

**Mediator.** The part of a synchronizer that collects confirmations for a request, decides the verdict, and sends each participant the verdict for the views it took part in.

**Member.** A participant or synchronizer known to a synchronizer's topology, with its signing key.

**Node seed.** A per-action secret derived from the transaction seed, from which contract ids are computed. A recipient can check the ids of the creates it sees without learning the rest of the tree. The transaction seed itself is derived by the submitting participant from fresh randomness, its own id and the client's seed.

**Nullifier.** A value a request declares for each contract it consumes. The ordering layer refuses a second in-flight request with the same nullifier, which catches a double spend at order time. See [Order-time conflicts](../pieces/order-time-conflicts.md).

**Offset.** A transaction's position in one synchronizer's order, as a participant stored it. Compare *ledger offset*.

**Orderer.** The interface that assigns sequence numbers to batches of envelopes. The in-process sequencer and the Solana submitter both implement it.

**Package id.** The SHA-256 of a contract component's bytes. Every contract records the package id of the code that created it, and the id is part of the contract id, so a contract names exactly one build of its code. An existing contract always runs that build; a new create runs the build its submitting participant vetted.

**Participant.** A node that hosts parties, runs their contracts, validates what they see, and keeps their projection of the ledger in its own SurrealDB database.

**Party.** A ledger identity that signs, observes and controls contracts. A participant hosts it.

**Projection.** The part of a transaction a party (or a set of parties) is entitled to see. A participant stores the projection for the parties it hosts; no node holds the whole ledger.

**Pruning.** Deleting a participant's history up to an offset: archived contracts, old transactions and old ACS commitments. Active contracts and topology stay. See [Pruning a participant's history](../pieces/pruning.md).

**Reassignment.** Moving a contract from one synchronizer to another, in two steps: an unassignment on the source synchronizer and an assignment on the target. See [Reassignment](../pieces/reassignment.md).

**Record time.** The time the ordering layer stamps on a message when it orders it, so every participant sees the same one. A confirmer checks a transaction's ledger time against it.

**Relay.** In Solana ordering, the service that holds batch payloads and delivers them to members. The chain fixes the order; the relay cannot change it or forge a payload.

**Root hash.** The hash that commits to a whole request: its views and its submitters. The submitter signs it, and every participant checks its own views against it.

**Sequencer.** The part of a synchronizer that gives each batch of envelopes its sequence number and delivers it to its recipients.

**Settlement notice.** A broadcast that a request has been decided, so participants that took no part can release their locks without learning the verdict.

**Signatory, observer, controller.** A contract's signatories must authorize its creation and archival; its observers see it; a choice's controllers may exercise it. Signatories and observers together are the stakeholders.

**Source bundle.** Everything needed to rebuild one contract component: its source, its lockfile, its vendored dependencies and the toolchain pin, named by a hash of their contents (its source id). Rebuilding a bundle reproduces the component's bytes, and so its package id. Every vetting names the bundle its package was rebuilt from.

**Spine.** The chain of hashes that connects a view to the root hash, so a participant can prove its view belongs to the request without seeing the others.

**Synchronizer.** One ordering authority, as in Canton: it orders and delivers messages, and its mediator issues verdicts. Every message carries the synchronizer that ordered it, and offsets compare only within one synchronizer. The `altcanton-sync` node runs one, with the sequencer (or, under Solana ordering, a counter of the Solana ordering program and the relay), the mediator and the topology admin service. The code calls it a domain.

**Template.** The type of a contract: its fields, its signatories and observers, and its choices. In alt-canton a template is Rust code compiled into a WASM component.

**Topology ledger.** A synchronizer's ordered history of `Member`, `Hosting`, `PartyKey`, `VettedPackage`, `DomainParameters` and `DomainKey` transactions, which every node folds into the state it reads: who exists, who hosts whom, which key signs for whom, which builds each participant runs, the synchronizer's parameters, and the topology key that signs the synchronizer's own mappings. See [The topology ledger](../pieces/topology.md).

**Upgrading.** Running an existing contract under a later build of its module. Every build declares a version, and the `vet` tool and the participant refuse a build that is not a compatible upgrade of the builds before it, under Canton's rules. The interpreter can run a contract under another build; requests that name the build are still to come. See [Upgrading contract code](../pieces/upgrading.md).

**User, right.** A user is the identity a token names. Its rights say which parties it may act or read as, and whether it administers the participant (`ParticipantAdmin`). Both are Canton's. See [Authentication and authorization](../pieces/authentication.md).

**Verdict.** The mediator's decision on a request: accept or reject. A participant commits a view only on an accepting verdict.

**Vetting.** A participant's statement on a synchronizer's topology ledger, co-signed by that participant, that it runs one package of a module, at the version the package declares. A participant may vet several builds of one module, at different versions. A view that runs a package some informee's host has not vetted is rejected. Canton calls the same mapping vetted packages.

**View.** The part of a request one set of informees receives: a subtree of actions with its inputs. Views nest, forming a view tree.

**Watermark.** The next sequence a participant expects from one synchronizer, one past the last it applied. It resumes from there after a restart.

**Witness.** A party that sees an action because it is an informee of that action or of an action above it in the tree. Seeing a contract this way, without being its stakeholder, is called divulgence.


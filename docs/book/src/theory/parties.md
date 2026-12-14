# Who stands behind a party id

Every contract and every choice on a Canton ledger names its parties by **party id**, and nothing else. This chapter asks who, or what, stands behind such a name. It answers by comparison with something everyone knows: an email address, which also looks like a plain name, and also works only because of the infrastructure and cryptography behind it.

> **The short answer.** A party id is to Canton what an address is to email. Behind it stand four roles: a real-world **principal**, an **agent** that acts for it, a **host** participant that validates and stores for it, and the **identifier** itself. The ledger sees only the identifier. The keys decide who may act in its name, and the topology ledger says which participant hosts it.

The chapter follows our short film *Canton Parties*, which tells the same story with animations.

## Start with email

Take Alice and her email address. Four roles stand behind it:

| Role | In email |
|---|---|
| Person | Alice herself |
| Mail client | the app or browser that acts for her |
| Mail server | receives, stores and sends her mail |
| Address | the name everyone else writes to |

Nobody who writes to `alice@example.com` sees Alice, her laptop or her server. They see the address, and the infrastructure does the rest: DNS says which server receives mail for `example.com`, and signatures (DKIM from the server, or PGP from Alice's own key) let a reader check who sent a message.

## The same four roles in Canton

| Role | In Canton | Like |
|---|---|---|
| **Principal** | one or more real-world actors, people or organizations | the person |
| **Agent** | a machine that acts for the principal: an app that signs it in, or a wallet | the mail client |
| **Host** | a participant node that validates, confirms and stores for the party | the mail server |
| **Identifier** | the party id, the name on the ledger | the address |

**The ledger sees only the identifier.** A contract's signatories and observers, a choice's controllers, a transaction's submitters: all are party ids. Who Alice really is, and which machine signed for her, stay off the ledger. That is by design. It keeps the ledger's rules simple, and it lets the same rules serve a person, a company or a consortium.

## Anatomy of a party id

A party id has two parts, `hint::namespace`:

- the **hint** is a name the creator picks, such as `alice`;
- the **namespace** is the fingerprint of a public key, the key that created the party and controls it.

An email domain points to servers. A namespace points to a key. That is the main difference between the two kinds of name: whoever owns `example.com` owns every address in it through a registrar, while whoever holds the namespace key owns every party in it through cryptography, with no registrar in between.

In alt-canton a party id is `name::fingerprint`, where the fingerprint is `SHA-256("altcanton-fingerprint-v2" ‖ scheme tag ‖ key length ‖ key)` in hex, so it names the key's signature scheme as well as its bytes. The topology ledger refuses a party whose id does not have that shape, or whose fingerprint does not name the key that creates it. Once created, the id never changes, even when the keys behind it rotate ([party keys](../pieces/party-keys.md)).

## What plays DNS

An email address is useless without DNS to say which server takes its mail. A party id is just as useless without a record of which participant hosts it. In Canton, and in alt-canton, that record is the **topology ledger** of each synchronizer: a signed, ordered history of which members exist, which participant hosts which party, and which key belongs to which party ([the topology ledger](../pieces/topology.md)). Where DNS answers "which server is it now?", the topology ledger answers "which participant hosted it at this point of the order", so every participant judges a transaction against the same hosting.

## Local or external: where the keys sit

Parties come in two shapes, and the difference is where the signing key sits.

| | Local party | External party |
|---|---|---|
| Signing key | in the host | in the agent, a wallet |
| Namespace | the host's key | the party's own key |
| Submitting | one step | prepare, sign, execute |
| Can the host submit alone? | yes | never |
| In email | like DKIM: the server signs | like PGP: Alice's own key signs |

**A local party** trusts its host completely. Alice's app signs her in to her participant, which signs and submits for her in one step. In Canton, the app holds user rights that let it act as `alice`. alt-canton has no users yet: any client that reaches a participant's submission service may act as any local party that participant hosts with submission permission, which is one reason the transport is local only.

**An external party** keeps its key in its own agent. The host prepares the transaction and returns its root hash, the wallet checks the transaction and signs the hash, and the host executes it, then confirms and stores. The host can still refuse to submit, but it can never submit in the party's name on its own. In alt-canton the wallet is `altcanton-wallet`, and every participant checks the party's signature before it judges any view.

Both kinds look the same on the ledger. Only the namespace tells them apart.

## When a group stands behind one party

A principal can be several organizations. Canton then uses a **decentralized party**: each member has a party of its own and runs a host of its own, the members share one namespace, and a transaction needs confirmations from a threshold of the hosts. It is like a group address such as `team@example.com`, but no single server is in charge.

Canton Network runs on such a party, the DSO, owned by the super validators. Every super validator node hosts it, and a DSO transaction needs confirmations from two thirds of those hosts, so with seven hosts, five. The DSO signs the network's core rules, while each member votes and collects rewards as its own party. So the DSO has two thresholds: hosts confirming each transaction, and members voting on each change.

**alt-canton built the hosting half of this in piece 6** ([multi-host parties](../pieces/multi-host-parties.md)). A party's hosting on the topology ledger names every host, each with a permission to submit, confirm or only observe, and a confirmation threshold. Every host receives the party's views, and the mediator settles the party's vote at its threshold of confirming hosts, as Canton does. A party hosted at a threshold above one therefore no longer rests on one participant's checks: it trusts that fewer than its threshold of hosts are dishonest ([Why local validation is enough](local-validation.md)). The shared namespace is not built: a party id still names one key, so the owner of a local party is one host. A party that must not trust any one host should be external, with its key outside every participant.

## Four roles, three shapes

| | Local | External | Decentralized |
|---|---|---|---|
| **Principal** | one person or organization | one person or organization | a group of organizations |
| **Agent** | an app that signs it in | a wallet that holds the keys | each member's own app |
| **Host** | one node, holds the keys | one node, never submits alone | many nodes, one threshold |
| **Identifier** | in the host's namespace | in its own namespace | a shared namespace, plus each member's own id |
| **In alt-canton** | built | built | several hosts and a threshold built in piece 6; no shared namespace |

One name on the ledger, and many ways to stand behind it.

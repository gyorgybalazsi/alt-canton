# Authentication and authorization

The ledger is signed end to end, but a node's gRPC port used to answer anyone who reached it.
Whoever reached a participant's `--listen` could submit as, and read for, every party the node
hosts, and whoever reached a synchronizer could rewrite its topology through `TopologyAdmin`.
Issue #317 closes those doors the way Canton closes them: TLS on every connection, a bearer token
on every call, and users with rights on the participant. The
[design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/317-api-auth.md) gives
the Canton sources it reimplements and every departure.

Everything here but the sequencer's member authentication is off by default. A node without
these flags serves and dials plaintext and reads no user token, exactly as before. Issue #387 adds
the one that is on: the sequencer requires each member to prove it holds its topology key, as
Canton's does.

## TLS

`--tls-cert <pem>` and `--tls-key <pem>` put TLS 1.3 on a participant's `--listen` and on a
synchronizer's, on either ordering path. `--tls-client-ca <pem>` also requires a client
certificate that CA signed: on every call to a participant, and on a synchronizer only for
`TopologyAdmin`, since its sequencer and relay take none (members prove who they are with their
member keys instead, below).

A client uses TLS when its URL is `https://`, and is then given the CA to check the server by:
`--synchronizer-ca` inside a participant's `--domain` block (with an optional
`--synchronizer-client-cert` and `--synchronizer-client-key`), `--relay-ca` beside `--relay`, and
`--ca`, `--client-cert` and `--client-key` on `altcanton-wallet` and `altcanton-topology`. An
`https://` URL without a CA, or a CA for an `http://` URL, is refused at startup rather than
quietly ignored.

Two departures from Canton: no `optional` client authentication, and TLS 1.3 only where Canton
accepts 1.2.

## Tokens

`--auth <verifier>` turns tokens on. The verifiers are Canton's: `unsafe-hmac256=<secret file>`
(for tests and demos: whoever holds the secret mints any token), `rs256-crt=<pem>`,
`es256-crt=<pem>` and `jwks=<url>`, which fetches the identity server's keys and refreshes them
every five minutes, as Keycloak and Auth0 publish them.

A token is a plain JWT in Canton's audience-based format. `sub` names the user. `aud` must name
this node: `https://daml.com/jwt/aud/participant/<participant id>` for a participant, and
`https://daml.com/jwt/aud/synchronizer/<domain>` for a synchronizer, unless
`--auth-target-audience` says otherwise. So a token minted for one node is refused by every other.
Every other claim is ignored, so a token straight from Keycloak or Auth0 works.

`exp` is required, at most 24 hours ahead. `--auth-max-token-lifetime <seconds>` changes the bound,
and `none` lifts it and makes `exp` optional, which is Canton's default; the 24-hour bound is a
departure. A token whose `nbf` or `iat` lies in the future is refused, and `--auth-leeway
<seconds>` tolerates clock skew.

A client sends its token as `authorization: Bearer <token>`. The tools read it from a file:
`altcanton-wallet --token-file` and `altcanton-topology --token-file`. `just token <secret file>
<user> [<audience>]` prints an hour's token for a node under `unsafe-hmac256`.

## Users and rights on the participant

A participant keeps its users in its own database. At startup under `--auth` it creates
`participant_admin`, holding `ParticipantAdmin`, and one more administrator for each
`--admin-user <id>`. `UserManagementService` creates users and grants and revokes their rights,
with Canton's names and codes.

The rights are Canton's: `ParticipantAdmin`, `CanActAs`, `CanReadAs` and `CanExecuteAs` for one
party, and the any-party forms of the last three. `CanActAs` holds `CanReadAs` and `CanExecuteAs`
of the same party; each any-party right holds its per-party one. `ParticipantAdmin` holds no party
right: an administrator who wants to submit grants itself `CanActAs`.

Each call states what it needs, as Canton's do: a submission `CanActAs` every `act_as` party, a read
`CanReadAs` every party its filter names (or `CanReadAsAnyParty` for an any-party filter), and an
`Execute` of a prepared transaction `CanExecuteAs` an external submitter but `CanActAs` a local one.
A layer in front of the services verifies the token before any of them sees the call; the handler
then reads the user's rights, cached for five seconds, and checks them. A missing or bad token is
`UNAUTHENTICATED`, as is a user the participant does not know or has deactivated; a missing right
is `PERMISSION_DENIED`. A running read stream is checked again every five seconds and at the
token's expiry, and ends once the user loses a right it needs.

A request carries the user that sent it, filled from the token, and that user is part of the
command deduplication key, `[user, command id, act-as]`, as in Canton.

## The synchronizer's admin token

A synchronizer takes the same `--auth` flags. Under `--auth`, `TopologyAdmin` (its `Prepare`,
`Order` and `Lineage` calls) admits only a token whose user is one of its `--admin-user <id>`s,
repeatable. These users exist only in the flag: the synchronizer keeps no user store, as Canton's
Admin API keeps none for its `users` list. A synchronizer with `--auth` and no `--admin-user`, or
the other way round, refuses to start.

```sh
just token secret.txt operator https://daml.com/jwt/aud/synchronizer/default > operator.jwt
altcanton-sync --listen 127.0.0.1:50051 --topology-keypair topology.json \
  --auth unsafe-hmac256=secret.txt --admin-user operator
just topology http://127.0.0.1:50051 add member p1 <key> --sign p1.json --token-file operator.jwt
```

The sequencer and the relay on the same port take no admin token. The sequencer asks its
members for a token of their own, next.

## The sequencer's members

Issue #387 reimplements Canton's `MemberAuthenticationService`. Before it, `Submit` believed its
`sender` and `Subscribe` its `subscriber`, so anyone who reached the port could subscribe as a
participant, or as the mediator, and read the views addressed to it. Now a gRPC synchronizer
serves `SequencerAuthentication` beside the sequencer:

1. `Challenge(member, key)` answers a 32-byte nonce. It is the same nonce for every caller until it
   is consumed or 60 s pass, and only a valid signature consumes it, so nobody can knock a member's
   nonce away with junk.
2. The member signs `altcanton-member-auth-v1 ‖ nonce ‖ domain` with its topology key, the one its
   member transaction names, and `Authenticate` answers a random 32-byte token valid for an hour.
   The domain in the signature keeps a signature for one synchronizer from opening another.
3. Every `Submit` and `Subscribe` carries the token as the `altcanton-member-token` metadata entry.
   A `Submit` whose `sender` is not the token's member is refused, and so is a `Subscribe` for
   another member.

The mediator's name and `synchronizer` cannot be claimed this way: both order inside the
synchronizer's process. When the topology removes a member or replaces its key, every token of
that member under the old key is dropped and its open streams end with `UNAUTHENTICATED`.

A participant does all of this by itself, with its `--signing-keypair`; there is nothing to
configure. `altcanton-sync --member-auth off` turns the check off, for a test that drives the
sequencer with a bare client. The chain path has no sequencer, and refuses the flag.

**A participant subscribes before the domain admits it**, because delivery is live-only and it
must see its own member transaction. So a name the topology has never held may authenticate as a
*candidate*, with the key its member transaction will carry. A candidate may subscribe but not
submit; when the domain admits the name under that key its tokens and stream become a member's,
and when it admits the name under any other key they are dropped and the stream ends. A name the
topology held once and removed is never a candidate again. A candidate holds one stream per name
and key, and that stream ends when its token expires, an hour after it authenticated, unless the
domain admitted it first. Canton has no candidate: it onboards a member before it connects and
sends it the topology it missed. At most 256 candidate nonces, tokens and streams live at once.

Two more departures: a token's expiry does not end a stream that is already open, since a
participant stops when its stream ends and would stop every hour; and the lifetime is a flat hour,
where Canton draws each token's from a random spread.

## Seeing it run

`just demo-tickets-up auth` runs the [ticket demo](../guide/demos.md#the-ticket-purchase-demo) with
all of this on. The demo makes a CA and an HMAC secret at start, under `.demo/auth/`. Every port
takes TLS. The synchronizer admits only `operator`. Each participant's `participant_admin` creates
one user for its party, `scroogebank`, `ticketwizard` or `alice`, with `CanActAs` that party, and
every command and read from then on goes with that user's token. Before the purchases, the demo
shows three refusals and fails unless each answers its code:

| Attempt | Answer |
|---|---|
| A topology transaction ordered without a token | `UNAUTHENTICATED` |
| `scroogebank` submitting as Alice through `bank` | `PERMISSION_DENIED` |
| `scroogebank`'s token at `buyer`, a participant it does not name | `UNAUTHENTICATED` |

## Limits

- **A removed member may see a few more sequences.** Its stream ends once the synchronizer's
  mediator folds the removal, which runs beside delivery rather than inside it. Canton's
  revocation is asynchronous in the same way.
- **Anyone may hold candidate places** until the domain admits the names, and one caller with
  256 keys can fill all of them for an hour, which keeps a new participant from connecting before
  its admission. Issue #462 replaces candidates with onboarding from a topology snapshot, as
  Canton does. A candidate receives only broadcasts, which carry topology transactions, mediator
  verdicts and settlement notices, and what is addressed to its name, which nothing is before
  the name is a member.
- **The admin address is plaintext.** Under `--auth`, party and package management on
  `--admin-listen`, and the pruning service on `--listen`, need a `ParticipantAdmin` user's token
  (issue #415), but no `--tls-*` flag reaches `--admin-listen`, so keep it on loopback.
- **Key rotation for a fixed verifier takes a restart.** A new certificate or secret is read at
  startup; a JWKS verifier rotates on its own.
- **No identity providers.** One issuer per node, as Canton's single-issuer setup.

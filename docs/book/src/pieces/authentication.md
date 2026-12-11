# Authentication and authorization

The ledger is signed end to end, but a node's gRPC port used to answer anyone who reached it.
Whoever reached a participant's `--listen` could submit as, and read for, every party the node
hosts, and whoever reached a synchronizer could rewrite its topology through `TopologyAdmin`.
Issue #317 closes those doors the way Canton closes them: TLS on every connection, a bearer token
on every call, and users with rights on the participant. The
[design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/317-api-auth.md) gives
the Canton sources it reimplements and every departure.

Everything here is off by default. A node without these flags serves and dials plaintext and
reads no token, exactly as before.

## TLS

`--tls-cert <pem>` and `--tls-key <pem>` put TLS 1.3 on a participant's `--listen` and on a
synchronizer's, on either ordering path. `--tls-client-ca <pem>` also requires a client
certificate that CA signed: on every call to a participant, and on a synchronizer only for
`TopologyAdmin`, since its sequencer and relay take none (members prove who they are by their
signatures).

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

The sequencer and the relay on the same port take no token. Members authenticate by their
signatures today, and by Canton's challenge once issue #387 builds it.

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

- **Members are not authenticated yet.** Anyone who reaches a synchronizer can still subscribe as
  any member and read its views in clear. Issue #387 adds Canton's member challenge.
- **The admin address is plaintext.** Under `--auth`, party and package management on
  `--admin-listen`, and the pruning service on `--listen`, need a `ParticipantAdmin` user's token
  (issue #415), but no `--tls-*` flag reaches `--admin-listen`, so keep it on loopback.
- **Key rotation for a fixed verifier takes a restart.** A new certificate or secret is read at
  startup; a JWKS verifier rotates on its own.
- **No identity providers.** One issuer per node, as Canton's single-issuer setup.

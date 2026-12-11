# #317 — Authenticate and authorize the participant and admin APIs, as Canton does

**Issue:** [#317](https://github.com/gyorgybalazsi/alt-canton/issues/317), any process that reaches
a port can act as any keyless party the participant hosts, and the topology admin call answers
anyone. [#315](https://github.com/gyorgybalazsi/alt-canton/issues/315) (a participant admin API to
allocate parties and upload packages) is its companion: its calls take the admin right this
design defines.

**Status:** design. Nothing is built until György merges it. Eight questions wait for him (§10),
each with a recommendation. An independent review's eighteen findings are folded in.

**Sources.** The repository was read at `7843ba3` (main). Canton was read on 2026-12-08 at
`digital-asset/canton` `3694e3f`:

- `community/ledger-api-proto/.../v2/admin/user_management_service.proto` (`User`, `Right`, the
  required authorization of each call);
- `community/base/src/main/scala/com/digitalasset/canton/auth/`: `Claims.scala` (`ClaimSet`,
  `ClaimActAsParty`, `ClaimReadAsParty`, `ClaimExecuteAsParty`, the `*AnyParty` claims,
  `ClaimAdmin`, `ClaimApiArea`), `Authorizer.scala` (`rpc`, `stream`, `notExpired`),
  `AuthServiceJWT.scala`, `CantonAdminTokenAuthService.scala`;
- `community/base/.../config/AuthServiceConfig.scala` (`Wildcard`, `UnsafeJwtHmac256`,
  `JwtRs256Crt`, `JwtEs256Crt`, `JwtEs512Crt`, `JwtJwks`, `targetAudience`, `targetScope`);
- `base/daml-jwt/.../AuthServiceJWTPayload.scala` (`StandardJWTPayload`, the audience- and
  scope-based formats, `scopeLedgerApiFull = "daml_ledger_api"`, the audience prefix
  `https://daml.com/jwt/aud/participant/`);
- `community/ledger/ledger-api-core/.../ledger/api/auth/RequiredClaims.scala`
  (`submissionClaims`, `executionClaims`, `eventFormatClaims`), `UserBasedOngoingAuthorization.scala`,
  and `services/{CommandSubmission,InteractiveSubmission,State,Update}ServiceAuthorization.scala`;
- `community/ledger/.../platform/config/UserManagementServiceConfig.scala`
  (`cacheExpiryAfterWriteInSeconds = 5`, `maxRightsPerUser = 1000`, `additionalAdminUserId`) and
  `community/base/.../user/store/UserManagementStore.scala`
  (`DefaultParticipantAdminUserId = "participant_admin"`);
- `community/synchronizer/.../sequencing/authentication/MemberAuthenticationService.scala` and
  `community/base/.../sequencing/authentication/MemberAuthentication.scala` (the sequencer's
  nonce challenge);
- `base/daml-tls/.../TlsConfig.scala` and the synchronizer's `PublicServerConfig.scala` (TLS
  defaults), `ApiUserManagementService.scala` (the self-protection guards), and
  `SubscriptionPool.scala` (a subscription closed at token expiry);
- the security configuration reference at
  https://docs.canton.network/global-synchronizer/reference/security-configuration.md (TLS keys,
  `client-auth`, `max-token-lifetime`, the Admin API's `users` list).

**The rule is reimplement, never port**: every name below that is Canton's is from those files on
that date, and every departure is named.

---

## 1. The problem, in one paragraph

**The ledger is signed, but the doors to it are open.** A request a participant orders is signed
by the participant's member key, and an external party's by its wallet, so nothing forges a
transaction at the synchronizer. But whoever reaches a participant's `--listen` port can call
`SubmitCommands` with any `act_as` the participant hosts, and read every hosted party's contracts
through #260's `StateService` and `UpdateService`. Whoever reaches a synchronizer's port can call
`TopologyAdmin.Order`, which the synchronizer signs with the domain's topology key, and can call
`Sequencer.Subscribe` under any participant's name and read the views addressed to it, in clear.
Every connection is plaintext. Canton closes each of these doors with TLS, a token that names a
user, rights on that user, and a member challenge at the sequencer.

## 2. What Canton does

**TLS on every API, optional, with optional client certificates.** The Ledger API and the Admin
API take the same `tls` block: `cert-chain-file`, `private-key-file`, an optional
`trust-collection-file`, and `client-auth.type` of `none`, `optional` or `require`, defaulting to
`optional` (`base/daml-tls/.../TlsConfig.scala`, `TlsServerConfig.clientAuth`). The minimum
protocol version defaults to TLS 1.2 (`defaultMinimumServerProtocol = "TLSv1.2"`). The sequencer's
public API takes TLS without client certificates, because "clients authenticate with a token based
protocol" (`PublicServerConfig.scala`).

**A bearer token names a user.** A call carries `Authorization: Bearer <JWT>`. The verifier is
one of `unsafe-jwt-hmac-256` (a shared secret, "for testing only"), `jwt-rs-256-crt`,
`jwt-es-256-crt`, `jwt-es-512-crt` (a certificate file) or `jwt-jwks` (a URL, cached five minutes).
With no auth service configured, Canton runs `Wildcard`: every call holds every claim. The
standard token's `sub` is the user id. Its format is chosen by `aud`: an **audience-based** token
names `https://daml.com/jwt/aud/participant/<participant id>` (or the configured
`target-audience`), a **scope-based** one carries `scope` `daml_ledger_api` (or the configured
`target-scope`). Canton main marks the scope-only format deprecated (`TODO (i#33090)`).
`max-token-lifetime` refuses a token without `exp` or with a longer one, and `jwt-timestamp-leeway`
tolerates clock skew.

**A user's rights live on the participant.** `UserManagementService` creates, reads, updates,
deletes and lists users, and grants, revokes and lists rights. A `User` has an `id` (at most 128
characters of `[a-zA-Z0-9@^$.!`\-#+'~_|:()]`), an optional `primary_party`, `is_deactivated`
("the user is denied all access to the Ledger API"), metadata and an `identity_provider_id`. A
`Right` is one of `ParticipantAdmin`, `CanActAs(party)`, `CanReadAs(party)`,
`CanExecuteAs(party)`, `IdentityProviderAdmin`, `CanReadAsAnyParty`, `CanExecuteAsAnyParty`,
`CanActAsAnyParty`, and two traffic rights. `CanActAs` contains `CanExecuteAs` and `CanReadAs`.
Every user-management call needs `ParticipantAdmin`, except that a user may read itself and its
own rights. At startup the participant creates `participant_admin` with `ParticipantAdmin`, and
`additional-admin-user-id` adds one more admin.

**Each call states what it requires, and the request supplies the parties.**
`RequiredClaims.submissionClaims` asks, for `Submit`: the request's `user_id` must match the
token's user (an empty one is filled in from it), and the user needs `CanActAs` for every `act_as`
and `CanReadAs` for every `read_as`. A reassignment needs `CanActAs(submitter)`. In interactive
submission, `PrepareSubmission` needs only read rights over the submitters ("at preparation time
the executeAs parties are only reading"), and `ExecuteSubmission` needs `CanExecuteAs` for the
prepared transaction's `act_as`. A read call needs `CanReadAs` for every party in
`filters_by_party` and `CanReadAsAnyParty` when `filters_for_any_party` is set; `GetLedgerEnd`
needs only an authenticated caller. A missing or invalid token answers `UNAUTHENTICATED`, a missing
right `PERMISSION_DENIED`.

**Rights are re-read, and streams are cut when they lapse.** A user's rights are cached for
`cacheExpiryAfterWriteInSeconds` (5 s), and `UserBasedOngoingAuthorization` re-checks a running
stream at the same interval, aborting it when the user's rights no longer cover it. `Authorizer`
also ends a stream when the token expires.

**The Admin API is separate.** Each node's Admin API takes the same TLS block and, in Canton 3.x, the
same auth services with a `users` list of `{ user-id, allowed-services }`: the users there need not
exist in the participant's user store. `CantonAdminTokenAuthService` mints a token at every
startup that only Canton's own internal services use, because those services call the Ledger API
over gRPC.

**A sequencer authenticates its members by challenge.** The member asks for a challenge and gets a
nonce plus the fingerprints of its keys the topology allows; a name the topology holds no key for
gets none. It signs the nonce concatenated with the synchronizer's id, under a key whose usage is
`SequencerAuthentication`. The sequencer checks the signature against the member's topology keys,
consumes the nonce, and issues a token with an expiry, which the member presents on every `Send`
and `Subscribe`. Tokens are invalidated when the member's key is revoked or the member deactivated
(`MemberAuthenticationService.scala`), and a running subscription is closed when its token expires
(`SubscriptionPool.scala`, `TokenExpired`); Canton's client then resubscribes from where it stopped.

## 3. What this repository has today

| Listener | Services | What checks the caller |
|---|---|---|
| participant `--listen` | `Submission`, `StateService`, `UpdateService` | Nothing. `submission.rs` checks only that the node hosts each `act_as` (`hosted_on`). |
| synchronizer `--listen`, `--ordering grpc` | `Sequencer`, `TopologyAdmin` | Nothing. `Submit` trusts `sender`, `Subscribe` trusts `subscriber`. `topology.proto` says so: "**No authentication** … whoever reaches the synchronizer's listen address can rewrite its topology." |
| synchronizer `--listen`, `--ordering solana` | `Relay`, `TopologyAdmin` | `Store` and `Fetch` carry a member signature (`relay.proto`); `TopologyAdmin` checks nothing. |

The participant's own calls into its service (`auto_assign`) are in-process, through the
`SubmissionService` value, not over gRPC (`main.rs`, "the service exists whenever something uses
it"). The mediator subscribes in-process too (`altcanton-sync/src/main.rs`, `handle.subscribe`).
Every client is in this repository: the participant's `client::connect` to the synchronizer, the
relay client, `altcanton-wallet`, `altcanton-topology`, and the demos' `ledger_client` helpers.
`tonic` is 0.14, with no TLS feature on.

## 4. Decisions

**D1. TLS is a flag on every listener and every client, and plaintext stays the default.** A
listener takes `--tls-cert <pem>` and `--tls-key <pem>`. On the participant's listener and the
synchronizer's admin service, `--tls-client-ca <pem>` also requires a client certificate signed by
that CA (Canton's `client-auth` `require`). **Three departures from Canton, each named:** we leave
out `optional`, Canton's default, because a certificate that is checked only when offered adds
nothing a token does not; we accept TLS 1.3 only, where Canton's minimum is 1.2, because every
client is in this repository and none needs 1.2; and the synchronizer's sequencing service, like
Canton's public sequencer API, takes no client certificate, since members authenticate by
challenge (D12). A client uses TLS for an `https://` URL. The participant takes
`--synchronizer-ca <pem>`, `--synchronizer-client-cert <pem>` and `--synchronizer-client-key <pem>`
inside each `--domain` block, since each domain may have its own CA (and `--relay-ca` the same way
under `--ordering solana`); `altcanton-wallet`, `altcanton-topology` and the demos' `ledger_client`
take `--ca`, `--client-cert` and `--client-key`. `tonic` gets `tls-aws-lc`, the backend
canton-event-graph-syncer already chose (its PR #43) and that is already in `Cargo.lock`. A node
that turns on tokens on a non-loopback plaintext listener logs a warning at startup and still
starts. That warning is ours; Canton logs only that an API runs "without tls"
(`ApiServiceOwner.scala`).

**D2. A token is a JWT carried as `authorization: Bearer <token>` metadata, in Canton's
audience-based format.** `sub` is the user id. `aud` must contain the target audience, by default
`https://daml.com/jwt/aud/participant/<participant id>`, or `--auth-target-audience`. `exp` is
honoured when present; `--auth-max-token-lifetime` makes it required and bounds it, as Canton's
`max-token-lifetime` does. `--auth-leeway <seconds>` tolerates skew. We accept no scope-only token,
because Canton main is removing that format, and we ignore a token's `scope` (Q4).

**D3. The verifier is one flag, and the default keeps today's behaviour.** `--auth none` (the
default) is Canton's `Wildcard`: every call holds every right and no token is read. The others are
`--auth unsafe-hmac256=<secret file>`, `--auth rs256-crt=<cert pem>`, `--auth es256-crt=<cert pem>`
and, per Q1, `--auth jwks=<url>`. We leave out Canton's `jwt-es-512-crt`: one curve per family is
enough until someone asks, and adding it is one match arm. The library is `jsonwebtoken` (12.0.0
today) on its `aws_lc_rs` backend.

**D4. Users and rights live in the participant's store, in two tables.** `ledger_user:⟨id⟩` holds
`primary_party` and `is_deactivated`; `user_right:[user, kind, party]` holds one right (party empty
for the rights that name none). Each write is one `Script`, so a grant of several rights lands
whole. We name the table `ledger_user`, not `user`, to keep clear of SurrealDB's own `USER`
statement. Ids follow Canton's syntax and length; a user holds at most 1000 rights
(`maxRightsPerUser`). At startup the participant creates `participant_admin` with
`ParticipantAdmin` when it is absent and leaves an existing one as it is, and `--admin-user <id>`
does the same for one more (Canton's `additional-admin-user-id`). **Canton's three self-protection
guards are adopted** (`ApiUserManagementService.scala`): a user cannot deactivate itself, delete
itself, or revoke its own `ParticipantAdmin`, so the last administrator cannot lock everyone out by
accident.

**D5. The rights are Canton's, less the ones nothing here can use** (Q3). `ParticipantAdmin`,
`CanActAs`, `CanReadAs`, `CanExecuteAs`, `CanActAsAnyParty`, `CanReadAsAnyParty`,
`CanExecuteAsAnyParty`. `CanActAs(p)` contains `CanExecuteAs(p)` and `CanReadAs(p)`; each
`*AnyParty` right contains its per-party one; and `CanActAsAnyParty` contains `CanReadAsAnyParty`
and `CanExecuteAsAnyParty` (`Claims.scala`). **`ParticipantAdmin` contains no party right**, as in
Canton: an administrator who wants to submit grants itself `CanActAs`. A right names a party by its
full id, `name::fingerprint`; granting a right does not check that the party exists or is hosted
here, as in Canton, and the existing hosting check still runs at submission.

**D6. Each RPC states its requirement, as Canton's `RequiredClaims` do.**

| Call | Requires |
|---|---|
| `SubmitCommands`, `SubmitAndWaitForTransaction` | `CanActAs` for every `act_as`; `CanReadAs` for every party the transaction format reads (`eventFormatClaims`) |
| `Reassign` | `CanActAs(submitter)` |
| `Assign` | `CanActAs(submitter)`; with an empty submitter, see Q5 |
| `Prepare`, `PrepareReassign` | `CanReadAs` for every submitter (Canton: "only reading") |
| `Execute`, `ExecuteReassign`, `ExecuteAndWaitForTransaction` | for every submitter of the prepared request, read from the participant's own `prepared` map: `CanExecuteAs` when the submitter is external at execution, **`CanActAs` when it is local** (Q7); plus the format's `CanReadAs` |
| `GetActiveContracts` | `CanReadAs` for every key of the event format's `filters_by_party`; `CanReadAsAnyParty` when `filters_for_any_party` is set |
| `GetUpdates`, `GetUpdateByOffset`, `GetUpdateById` | the same, over every event format the `UpdateFormat` holds (`include_transactions` and `include_reassignments`), as `updateFormatClaims` unions them |
| `GetLedgerEnd` | an authenticated, active user |
| `UserManagementService.*` | `ParticipantAdmin`; `GetUser` and `ListUserRights` also for the caller's own id |
| #315's calls | `ParticipantAdmin` |
| `PruningService.*` (#254) | `ParticipantAdmin` (#415) |

A deactivated user is refused every call. Errors are Canton's: `UNAUTHENTICATED` for a missing,
malformed, unverifiable or expired token, `PERMISSION_DENIED` for a missing right.

**The Execute check reads the prepared request without taking it.** `execute_inner` removes the
entry from `prepared` before it checks anything (`submission.rs`, `prepared.lock().remove`). The
rights check runs on a look-up first, so a caller without the right cannot discard another user's
prepared request. **We accept by name** that any user with read rights can fill the 1024 prepared
slots (`PREPARED_CAPACITY`) and so delay others' `Prepare`: the slots are freed as they are
executed or expire, and a per-user bound waits for a real deployment that needs one.

**D7. A submission names its user, and the user joins the change id.** `SubmitCommandsRequest`,
`ReassignRequest`, `AssignRequest` and `ExecuteRequest` gain `string user_id`, filled from the
token when empty and refused when it names another user, as Canton's `MatchUserId` does (Canton
applies it to `ExecuteSubmission` too). An `Execute` must name the user that called `Prepare`,
which the participant keeps beside the prepared request: one user cannot run another's preparation.
Canton's change id is `(user id, command id, act_as)`, so `dedup::ChangeId::new` takes the user id,
and `altcanton_view::dedup`'s record id becomes `dedup:[user_id, command_id, act_as]`. Reassignments
have no command id and no deduplication today, so for them `user_id` serves only the match. Under
`--auth none` the participant ignores a client's `user_id` and uses the empty string, so every
existing client keeps one change space. The change ids the store already holds stop matching,
which matters only for a request resent across the upgrade inside the deduplication window.

**D8. The check is split where the async work starts.** A tower layer in front of the services
reads the bearer token, verifies it and puts the claims in the request's extensions, or answers
`UNAUTHENTICATED`. It is a layer rather than a tonic interceptor because a JWKS verifier may have
to fetch keys: a background task refreshes the key set on Canton's 5-minute cache, and an unknown
`kid` triggers one refresh, awaited in the layer. Each handler then resolves the user's rights
through a cache with Canton's 5 s expiry, and runs one pure function,
`authorize(&rights, &required) -> Result<(), Status>`. The pure function is where the table in D6
is tested.

**D9. A stream is re-checked every 5 s and at the token's `exp`.** `GetUpdates` and
`GetActiveContracts` end with `PERMISSION_DENIED` once the user loses a right the stream needs or is
deactivated, and with `UNAUTHENTICATED` once the token expires, as `UserBasedOngoingAuthorization`
and `Authorizer.stream` do. We leave out Canton's `tokenExpiryGracePeriodForStreams`: a client
resumes a read stream from its last offset, so an ended stream loses nothing. The interval is a
config value, so a test can shorten it.

**D10. The synchronizer's `TopologyAdmin` takes an admin token.** The synchronizer takes the same
`--auth` verifier, with `--auth-target-audience` defaulting to
`https://daml.com/jwt/aud/synchronizer/<domain>` (our own string: Canton's Admin API has no
standard audience), and `--admin-user <id>` (repeatable) lists the users who may call
`TopologyAdmin`. This is Canton's Admin API `users` list, with `allowed-services` fixed to the one
admin service the synchronizer has. Like Canton's, these users exist only in the flag.
`altcanton-topology` gains `--token-file`.

**D11. No internal admin token.** Canton mints one because its own services reach the Ledger API
over gRPC. Ours reach the service in-process (§3), so they pass no auth layer and need no token. A
later change that routes an internal caller through gRPC must revisit this.

**D12. The sequencer should authenticate members by Canton's challenge, under its own issue**
(Q2). The sketch, for that issue to start from:

- A `SequencerAuthentication` service on the synchronizer's listener. `Challenge(member)` returns a
  32-byte nonce, the same one until it is consumed or 60 s pass, as Canton's is, and only to a name
  the topology holds a member key for, which bounds what the synchronizer stores.
  `Authenticate(member, nonce, signature)` checks a signature by the member's topology key over
  `canon(MEMBER_AUTH_DS ‖ nonce ‖ domain)`, consumes the nonce, and returns an opaque random 32-byte
  token, kept in memory, valid for one hour. The new separator must pass
  `no_domain_separator_is_a_prefix_of_another`.
- `Submit` requires the token and refuses a `sender` other than its member. `Subscribe` checks the
  token **when the stream opens, and never cuts a running stream at expiry.** This departs from
  Canton, which closes the subscription and lets the client resubscribe from where it stopped. Our
  delivery is live-only and a participant stops when a stream ends (`run.rs`), so Canton's
  behaviour would halt every participant after an hour. The departure ends when delivery becomes
  resumable.
- When the fold removes a member or replaces its key, the synchronizer drops that member's tokens
  and closes its stream, as Canton invalidates them.
- The mediator's name and `SYNCHRONIZER` can never be claimed over gRPC: today anyone can subscribe
  as the mediator (`sequencer.rs`, `subscribe`) and read informee trees and responses.
- It is on by default once built, with `--member-auth off` for tests that drive the sequencer with
  a bare client. Canton's key usage `SequencerAuthentication` has no counterpart: a member has one
  key, and it signs.

**D13. A plain token from Auth0 or Keycloak works, with no custom claims.** The token carries
only standard claims: `sub` names the user, `aud` names the participant, `exp` bounds it. Every
right lives in the participant's store (D4), as in Canton's user management. We do not accept
Canton's older custom-claims token (`https://daml.com/ledger-api` with `actAs`/`readAs`), which the
identity providers cannot issue without custom code. Other claims a provider adds (`azp`, `scope`,
`realm_access`, `iss`, `iat`) are ignored. What each provider needs:

- **Keys:** `--auth jwks=<url>` (Q1). Keycloak publishes RS256 keys at
  `/realms/<realm>/protocol/openid-connect/certs`, Auth0 at `https://<tenant>/.well-known/jwks.json`.
- **`aud`:** in Auth0, the API's identifier becomes `aud`, so the API is created with the target
  audience as its identifier. Keycloak adds no custom audience by default, so the client gets an
  *Audience* protocol mapper that adds it. `--auth-target-audience` can make it a short string,
  such as `altcanton-p1`.
- **`sub` is the participant user id.** An administrator creates the user under exactly that id
  and grants its rights. Keycloak's `sub` is a UUID (a service account's too); Auth0's is
  `auth0|<id>` for a person and `<client id>@clients` for a machine-to-machine client. Canton's id
  syntax admits `|`, `@` and `-`, so each fits as it is.

## 5. The wire

```proto
// altcanton-proto/proto/admin.proto (new), Canton's names, our messages.
service UserManagementService {
  rpc CreateUser(CreateUserRequest) returns (CreateUserResponse);
  rpc GetUser(GetUserRequest) returns (GetUserResponse);
  rpc UpdateUser(UpdateUserRequest) returns (UpdateUserResponse);
  rpc DeleteUser(DeleteUserRequest) returns (DeleteUserResponse);
  rpc ListUsers(ListUsersRequest) returns (ListUsersResponse);
  rpc GrantUserRights(GrantUserRightsRequest) returns (GrantUserRightsResponse);
  rpc RevokeUserRights(RevokeUserRightsRequest) returns (RevokeUserRightsResponse);
  rpc ListUserRights(ListUserRightsRequest) returns (ListUserRightsResponse);
}
message User { string id = 1; string primary_party = 2; bool is_deactivated = 3; }
message Right {
  message ParticipantAdmin {}  message CanActAs { string party = 1; }
  message CanReadAs { string party = 1; }  message CanExecuteAs { string party = 1; }
  message CanReadAsAnyParty {}  message CanExecuteAsAnyParty {}  message CanActAsAnyParty {}
  oneof kind {
    ParticipantAdmin participant_admin = 1; CanActAs can_act_as = 2; CanReadAs can_read_as = 3;
    CanReadAsAnyParty can_read_as_any_party = 5; CanExecuteAs can_execute_as = 6;
    CanExecuteAsAnyParty can_execute_as_any_party = 7; CanActAsAnyParty can_act_as_any_party = 8;
  }
}
// GetUser's and ListUserRights' empty user_id means the caller, as in Canton.
// UpdateUser takes a google.protobuf.FieldMask of "primary_party" and "is_deactivated".
// ListUsers pages with page_token / page_size, at most 1000 a page.
// Grant and Revoke answer the rights that actually changed, as Canton's do.

// altcanton-proto/proto/sequencer.proto: D12's sketch, for its own issue (Q2), not this build
service SequencerAuthentication {
  rpc Challenge(ChallengeRequest) returns (ChallengeResponse);
  rpc Authenticate(AuthenticateRequest) returns (AuthenticateResponse);
}
message ChallengeRequest     { string member = 1; }
message ChallengeResponse    { bytes nonce = 1; }  // exactly 32 bytes
message AuthenticateRequest  { string member = 1; bytes nonce = 2; altcanton.crypto.Signature signature = 3; }
message AuthenticateResponse { bytes token = 1; int64 expires_at = 2; }  // µs since the epoch
```

`Right`'s tags keep Canton's numbers, so tag 4 (`IdentityProviderAdmin`) stays unused and is
reserved. `SubmitCommandsRequest` gains `string user_id = 6`, `ReassignRequest` `= 5`,
`AssignRequest` `= 3` and `ExecuteRequest` `= 4` (D7).
`IdentityProviderConfigService`, `identity_provider_id`, `metadata` and the traffic rights are left
out (Q3).

## 6. What changes, by crate

| Crate | Change |
|---|---|
| `altcanton-auth` (new) | The JWT verifier and its four kinds, the claims, `Right`, the pure `authorize`, and the TLS config loaders for a server and a client. Both binaries need them and neither may depend on the other, which is why `altcanton-chain` exists too. No store, no tonic service. |
| `altcanton-proto` | `admin.proto` and the `user_id` fields. |
| `altcanton-store` / `altcanton-view` | `ledger_user` and `user_right`, their `Script` writes and reads, `participant_admin` at startup, and the user id in `dedup`'s record id (D7). |
| `altcanton-participant` | The auth layer, the per-RPC requirements, the rights cache, stream re-checks, `UserManagementService`, `user_id` in the change id and on the prepared request, the TLS client to the synchronizer and the relay, `altcanton-wallet --token-file --ca`. |
| `altcanton-sync` | TLS on `--listen`, the admin token on `TopologyAdmin`, `altcanton-topology --token-file --ca`. |
| `scripts/tasks.nu`, examples | `just token <secret file> <user> [<audience>]` prints an HS256 token for demos; the demo variant of Q6. |
| docs | A book chapter, "Authentication and authorization", and `CLAUDE.md`'s crate table (fifteen crates). |

## 7. Build plan

Three PRs, each `Part of #317` except the last, which `Closes #317`. They run one after the other:
each touches `altcanton-auth`, and the first two both change the participant's `config.rs` and
`main.rs`.

1. **A1, TLS.** It creates `altcanton-auth` with its TLS half, and puts TLS on every listener and
   client. Plaintext stays the default.
2. **A2, users and rights on the participant.** The verifier, the store tables,
   `UserManagementService`, the D6 table, `user_id` and the change id, stream re-checks, the wallet
   flags.
3. **A3, the synchronizer's admin token** (D10), the demo of Q6 and the book chapter.

D12 is its own issue (Q2), blocked by A1 for its TLS listener.

## 8. Tests the build must include

- **`authorize` against the D6 table, one row each**, including the containments of D5 and the
  negative ones: `ParticipantAdmin` alone cannot submit; `CanReadAs` alone cannot submit;
  `CanExecuteAs(alice)` alone executes a request whose submitter alice is external, and cannot
  execute one where alice is local, nor submit.
- **Execute's guards:** an `Execute` by a user without the right leaves the prepared request in
  place for its rightful caller; an `Execute` naming another user than the preparer's is refused.
- **Token edge cases:** wrong signature, wrong audience, expired, `exp` past the max lifetime,
  missing `exp` under `--auth-max-token-lifetime`, an unknown user, a deactivated user, a
  `user_id` that names another user, a JWKS `kid` that appears after startup. Each answers the code
  in D6.
- **A boundary row for every comparison:** `exp` exactly now with and without leeway, a user at
  exactly 1000 rights.
- **The self-protection guards of D4**, one test each, and `participant_admin` left as it is when it
  exists at startup.
- **End to end through a participant with `unsafe-hmac256`:** bob's token cannot act as alice; with
  the re-check interval and the cache expiry shortened to 200 ms, a revoked right ends a running
  `GetUpdates` within 2 s; `--auth none` passes the whole existing suite unchanged.
- **TLS:** a plaintext client against a TLS listener fails; a client without a certificate fails
  under `--tls-client-ca`; one with a certificate from another CA fails. Certificates come from
  `rcgen` at test time, so no key is committed.
- **Provider-shaped tokens:** a Keycloak-shaped token (UUID `sub`, `azp`, `realm_access`,
  `scope "openid profile"`) and an Auth0-shaped one (`sub` `abc@clients`, `aud` a list of two) pass
  when the user exists and the audience matches, against a local JWKS endpoint.
- **Sabotage rows** for the guards most likely to hide behind each other: the layer's verification
  and the handler's user lookup (a token for a deleted user must still fail), and the `user_id`
  match versus the `CanActAs` check.

## 9. Not in this design

- **TLS and credentials on the SurrealDB connection.** `--store-uri` takes `ws://`; `wss://` is a
  separate change in `altcanton-store`.
- **Identity providers** (`IdentityProviderConfigService`, several issuers), unless Q3 says otherwise.
- **Canton's newer user self-administration** (a user allocating its own party), and `read_as` on a
  submission, which alt-canton's commands do not have.
- **Key rotation for the verifier.** A new certificate takes a restart; JWKS rotates on its own.
- **Rate limiting and traffic accounts.**
- **The sequencer's member authentication** (D12), which Q2 recommends as its own issue.
- **The relay's `Fetch` signature.** It covers `root ‖ member` with nothing fresh, so a captured
  request can be replayed, but the replay returns only the leaf the attacker already saw in the
  captured response. The leak is that plaintext response, which A1's TLS closes. `Store`'s
  signature stays: the receipt needs it.

## 10. Questions for György

**Q1. Which verifiers in the first build?** *Recommendation: all four of D3, JWKS included.*
JWKS is how Keycloak and Auth0 publish keys, and canton-event-graph-syncer already authenticates
against Keycloak, so a JWKS verifier lets one identity server serve both. Leaving it out saves a
small HTTP fetch and a 5-minute cache.

**Q2. Is the sequencer's member authentication (D12) part of #317, or its own issue?**
*Recommendation: its own issue, blocked by A1, which you may want to rank high.* #317's acceptance
criteria do not name it, and scope only grows by your word. It matters: with the participant's door
shut, anyone who reaches the synchronizer can still subscribe as a participant, or as the mediator,
and read views in clear until #306 encrypts them. D12 sketches it, Canton's way, with one named
departure (a running stream is not cut at token expiry, because our delivery cannot resume).

**Q3. Leave out identity providers and their rights?** *Recommendation: yes.* One issuer per node,
no `identity_provider_id`, no `IdentityProviderAdmin`, no traffic rights. Multi-tenant participants
are the reason Canton has them; nothing here is multi-tenant. Adding them later is additive.

**Q4. Read Canton's new API-area scopes (`ledger:read`, `users:write` …) from a token?**
*Recommendation: not now, as a follow-up issue.* They narrow a token below its user's rights, which
helps a production client and not a demo; Canton's own scope parsing is still moving (the
scope-only format is being removed).

**Q5. Which stakeholder does `Assign` choose when the caller names none?** *Recommendation: the
first, in party-id order, that the participant may submit for on the target **and** the caller holds
`CanActAs` for; `PERMISSION_DENIED` when there is none.* Canton has no such call, so this extends
today's rule rather than departing from Canton.

**Q6. How do the demos run?** *Recommendation: auth off by default, and `just demo-tickets-up auth`
as the one demo with TLS, `unsafe-hmac256` and a user per party.* Its narration shows the bank's
token refused when it tries to act as the buyer. The other demos and the demo video (#277) are
unchanged.

**Q7. Must an `Execute` for a local submitter hold `CanActAs`, not only `CanExecuteAs`?**
*Recommendation: yes.* In Canton, `CanExecuteAs` exists for external parties: the party's own
signature is what authorizes, and the user only carries it. Here `Prepare` also accepts local
(keyless) submitters, and `Execute` then asks no signature for them, so `CanExecuteAs(alice)` for a
local alice would let a user order a transaction as alice with no `CanActAs`. The alternative is to
refuse local submitters in `Prepare`, which would break the mixed external-and-local requests the
reassignment tests use.

**Q8. Keep `exp` optional by default, as Canton does?** *Recommendation: yes.* A token without `exp`
is valid until its user is deactivated or loses its rights, which D9 enforces within 5 s.
`--auth-max-token-lifetime` makes it mandatory for whoever wants that.

## 11. Acceptance criteria

- Every gRPC listener (participant, synchronizer, relay) takes optional TLS by flag, with client
  certificates where D1 allows them; every client in the repo can connect to it. Plaintext is the
  default.
- `UserManagementService` creates users and grants and revokes Canton's rights (D5), stored in the
  participant's database; `participant_admin` exists at startup.
- With `--auth` set, every `Submission`, `StateService` and `UpdateService` call checks D6's
  requirement against the token's user, and an unauthenticated call is refused.
- `TopologyAdmin` requires an admin user's token when `--auth` is set on the synchronizer.
- D12 is filed as its own issue, blocked by A1 (Q2).
- `--auth none` leaves every existing test and demo passing; one demo runs with auth on (Q6).
- The book has a chapter on authentication and authorization.

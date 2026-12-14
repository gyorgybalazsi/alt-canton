# Command line

This page lists every flag of the `altcanton-participant` and `altcanton-sync` programs, and the usage of the admin tools. Each program parses its flags by hand and has no `--help`, so this page is the reference; the `just` recipes wrap the tools and the demos.

A flag takes the next argument as its value unless the table says it is a switch. A node refuses to start on an unknown flag, and on most flag combinations that would otherwise be ignored in silence. Durations in `-ms` flags are milliseconds.

## altcanton-participant

A participant is one node. It reads each synchronizer's ordered stream, applies the transactions its hosted parties witness into its own store, and serves clients on `--listen`. A synchronizer is one ordering authority; the flags and types still call it a domain (`--domain`, `DomainId`), the name Canton used before version 3. See [Several synchronizers](../pieces/several-synchronizers.md).

### Node

| Flag | Default | What it does |
|---|---|---|
| `--id <node-id>` | none, **required** | Names the node; it must not be empty and must differ from every synchronizer's `--mediator`. |
| `--component <module>=<path>` | none | Loads a WASM component as a build of a module; repeatable, and the same module may appear once per build the node vets. |
| `--signing-keypair <path>` | none | Key file of this node's member key on its gRPC synchronizers; **required** with `--store-uri` when any synchronizer orders over gRPC. |
| `--auto-assign-delay <seconds>` | `60` | Sets `d` for automatic assignment: a contract in transit to a synchronizer where this node hosts a stakeholder is assigned at a random time in `[d, 2d)`; fractions are allowed and `0` fires at once. |
| `--no-auto-assign` | off (switch) | Turns automatic assignment off; see [Reassignment](../pieces/reassignment.md). |
| `--ack-interval-ms <ms>` | `60000` | How often the node acknowledges its watermark to each chain synchronizer's relay; must be above 0. |
| `--submit <payload>` | none | Submits one payload (UTF-8 bytes) after subscribing; refused with `--store-uri`. |

A store-backed node may start with no `--component`: it runs the packages in its database, which an upload through the admin service fills (see [Package upload](../pieces/package-upload.md)). Without `--store-uri` the node only logs the ordered stream.

### Store

The store is the node's own SurrealDB database, which the node signs in to as a database user.

| Flag | Default | What it does |
|---|---|---|
| `--store-uri <ws://host:port>` | none | Address of the SurrealDB server; without it the node keeps no store. |
| `--store-pass <password>` | none, **required** with `--store-uri` | Password of the store's database user. |
| `--store-user <name>` | the `--id` | Database user the node signs in as. |
| `--store-ns <name>` | `altcanton` | SurrealDB namespace. |
| `--store-db <name>` | the `--id` | SurrealDB database, so several nodes can share one server with a database each. |
| `--pruning-batch-size <n>` | `1000` | How many offsets one batch of a prune deletes; must be above 0 (see [Pruning](../pieces/pruning.md)). |

### Synchronizers

`--domain <id>` opens a block. The flags after it, up to the next `--domain`, belong to that synchronizer. A command line with no `--domain` is one synchronizer named `default`, so a single-synchronizer node needs no block. A synchronizer id is given at most once. A per-synchronizer flag written before the first `--domain` is refused, because it names no synchronizer. More than one `--domain` requires `--store-uri`. Synchronizers must not share a `--mediator` name.

| Flag | Default | What it does |
|---|---|---|
| `--domain <id>` | `default` | Opens a block for the synchronizer with this id. |
| `--synchronizer <http(s)://host:port>` | none | The synchronizer's gRPC endpoint; **required** under `--ordering grpc`, refused under `solana`. |
| `--topology-key <key>` | none | The one key every topology transaction of the synchronizer must be signed by, as `<scheme>:<hex>` or a Solana address; **required** with `--store-uri`. |
| `--mediator <name>` | `mediator` | Name of the synchronizer's mediator, which informee trees are addressed to; must not be empty or equal to `--id`. |
| `--priority <int>` | `0` | The router's priority for the synchronizer; higher wins, and it ranks before the number of reassignments needed. |
| `--synchronizer-ca <pem>` | none | CA that checks an `https://` `--synchronizer`; needed for TLS to a synchronizer. |
| `--synchronizer-client-cert <pem>`, `--synchronizer-client-key <pem>` | none | Client certificate and key, given together, for a synchronizer that requires one; they need `--synchronizer-ca`. |
| `--ordering grpc\|solana` | `grpc` | Chooses the synchronizer's ordering path; see [Solana ordering](../pieces/solana-ordering.md). |
| `--rpc-url <url>` | none | Solana RPC endpoint; **required** under `solana`. |
| `--relay <url>` | none | The relay's gRPC endpoint; **required** under `solana`. |
| `--relay-key <address>` | none | The relay's public key, from which the counter's address derives; **required** under `solana`. |
| `--keypair <path>` | none | Solana keypair file, this node's key on the chain synchronizer; **required** under `solana`, and when the node also has a gRPC synchronizer it must be the same key as `--signing-keypair`. |
| `--relay-ca <pem>` | none | CA that checks an `https://` `--relay`. |
| `--fetch-timeout-ms <ms>` | `30000` | How long the reader waits for a fetch from the relay. |
| `--finality-timeout-ms <ms>` | `30000` | How long a submitter waits for its order to resolve. |
| `--poll-interval-ms <ms>` | `400` | How often the chain reader polls. |

The five chain flags from `--rpc-url` through `--relay-ca` need `--ordering solana`; under `grpc` they are refused. `--ordering solana` requires `--store-uri`. On a gRPC synchronizer the node's member key is `--signing-keypair`; on a chain synchronizer it is that synchronizer's `--keypair`, and one node must use one key on every synchronizer. How the router picks a synchronizer is in [Reassignment](../pieces/reassignment.md); the topology key is explained in [The topology ledger](../pieces/topology.md).

### Listeners, TLS and authentication

The listeners and their security are covered in [Authentication](../pieces/authentication.md).

| Flag | Default | What it does |
|---|---|---|
| `--listen <host:port>` | none | Binds the submission, ledger-read, pruning and (under `--auth`) user-management services; requires `--store-uri`. |
| `--admin-listen <host:port>` | none | Binds the admin services (party and package management) on an address of their own; requires `--store-uri`, must differ from `--listen`, and takes no TLS. |
| `--tls-cert <pem>`, `--tls-key <pem>` | none | Put TLS (1.3 only) on `--listen`; given together. |
| `--tls-client-ca <pem>` | none | Requires every client of `--listen` to present a certificate this CA signed; needs `--tls-cert` and `--tls-key`. |
| `--auth <verifier>` | `none` | Requires a bearer token on `--listen`; the verifier is `none`, `unsafe-hmac256=<secret file>`, `rs256-crt=<pem>`, `es256-crt=<pem>` or `jwks=<url>`. |
| `--auth-target-audience <aud>` | `https://daml.com/jwt/aud/participant/<id>` | The audience a token must carry. |
| `--auth-max-token-lifetime <seconds\|none>` | `86400` | The longest a token may live; `exp` is then required, and `none` removes the maximum and makes `exp` optional. |
| `--auth-leeway <seconds>` | `0` | Clock skew tolerated when checking token times. |
| `--admin-user <id>` | none | Creates a user with `ParticipantAdmin` at startup if absent, beside the built-in `participant_admin`; repeatable, and needs `--auth`. |

`--tls-*` flags and every `--auth*` flag need `--listen`, and `--auth-target-audience`, `--auth-max-token-lifetime` and `--auth-leeway` need `--auth`. Under `--auth`, every call on `--admin-listen` needs a token whose user holds `ParticipantAdmin`.

### Logging

The full event stream goes to a JSON file; stderr carries WARN and above by default. See [Watching a running network](../guide/observing.md). `RUST_LOG` selects the file's level.

| Flag | Default | What it does |
|---|---|---|
| `--log-file <path>` | `log/<id>.log` | The active log file; it must not be empty. |
| `--log-rolling daily\|hourly\|never` | `daily` | When the file rolls over, in UTC. |
| `--log-keep <n>` | `12` | Rolled files kept; `0` keeps all. |
| `--log-compress on\|off` | `on` | Gzips each rolled file. |
| `--log-level-stderr <level>` | `warn`, or `LOG_LEVEL_STDERR` | Level stderr carries: `off`, `error`, `warn`, `info`, `debug` or `trace`. |

### Other

`--submit` is described under Node. No other flag exists; any other argument stops the node with `unexpected arg`.

## altcanton-sync

`altcanton-sync` is the node that runs one synchronizer: it orders that synchronizer's messages and runs its mediator (the process that collects confirmations and issues the verdict). Under `--ordering solana` it also runs the relay (the service that stores batches off-chain and signs receipts).

### Node

| Flag | Default | What it does |
|---|---|---|
| `--listen <host:port>` | none, **required** | Binds the sequencer and the `TopologyAdmin` service under `grpc`, and the relay and `TopologyAdmin` under `solana`; a bare `host:port`, not a URI. |
| `--domain <id>` | `default` | The one synchronizer this process orders; stamped on every message. |
| `--mediator <name>` | `mediator` | Name of the mediator; must not be empty or `synchronizer`. |
| `--topology-keypair <path>` | none | The synchronizer's topology key, a Solana keypair file or an `ml-dsa-65:<seed hex>` file; **required** under `grpc`, refused under `solana`, where `--keypair` is the topology key. |
| `--next-topology-keypair <path>` | none | A key the topology key may rotate to; repeatable, `grpc` only. |
| `--confirmation-timeout-ms <ms>` | `30000` | How long, in record time, a request waits for confirmations; at least 1. |
| `--deadline-backstop-ms <ms>` | `30000` | The wall-clock backstop for a request's deadline: a record-time deadline never fires on a network that orders nothing, so the mediator also settles a request this long after it arrived. |
| `--lock-ttl-ms <ms>` | `60000` | How long a contract lock holds before another order may take it over; must be strictly above `--confirmation-timeout-ms`. See [Order-time conflicts](../pieces/order-time-conflicts.md). |

### Mediator limits

These bound the mediator's memory. Each must be at least 1.

| Flag | Default | What it does |
|---|---|---|
| `--max-live-requests <n>` | `10000` | Aggregations live at once; the next tree is rejected as `mediator_overloaded`. |
| `--max-live-bytes <n>` | `268435456` | Encoded bytes of all live trees, summed. |
| `--max-tree-views <n>` | `1000` | Views one informee tree may carry; more is `malformed_tree`. |
| `--max-settled-roots <n>` | `100000` | Settled roots the mediator remembers at once. |
| `--max-settled-bytes <n>` | `268435456` | Envelope bytes the remembered settled roots keep, summed. |

### Listener, TLS and authentication

| Flag | Default | What it does |
|---|---|---|
| `--tls-cert <pem>`, `--tls-key <pem>` | none | Put TLS (1.3 only) on `--listen`, on either ordering path. |
| `--tls-client-ca <pem>` | none | Requires a client certificate for the `TopologyAdmin` service only; the sequencer and relay on the same port take none. |
| `--auth <verifier>` | `none` | Requires a bearer token on `TopologyAdmin`; verifiers are as on the participant. |
| `--admin-user <id>` | none | A user `TopologyAdmin` admits under `--auth`; repeatable, and **at least one is required** with `--auth`. |
| `--auth-target-audience <aud>` | `https://daml.com/jwt/aud/synchronizer/<domain>` | The audience a token must carry. |
| `--auth-max-token-lifetime <seconds\|none>` | `86400` | As on the participant. |
| `--auth-leeway <seconds>` | `0` | As on the participant. |

See [Authentication](../pieces/authentication.md).

### Solana ordering

These flags need `--ordering solana`. Under `grpc` they are refused, except `--fetch-timeout-ms`, `--finality-timeout-ms` and `--poll-interval-ms`, which are accepted and ignored. See [Solana ordering](../pieces/solana-ordering.md).

| Flag | Default | What it does |
|---|---|---|
| `--ordering grpc\|solana` | `grpc` | Chooses the ordering path. |
| `--rpc-url <url>` | none | Solana RPC endpoint; **required** under `solana`. |
| `--relay <url>` | none | The relay's own URL, which the mediator's reader dials; **required** under `solana`. |
| `--relay-key <address>` | none | The relay's public key; **required**, and it must equal the key `--relay-keypair` holds. |
| `--relay-keypair <path>` | none | The key the relay signs receipts with and the counter derives from; **required** under `solana`. |
| `--keypair <path>` | none | The synchronizer's Solana key, which is also the synchronizer's topology key; **required** under `solana`. |
| `--batch-dir <dir>` | none | Where the relay writes batches; **required** under `solana`. |
| `--relay-ca <pem>` | none | CA that checks an `https://` `--relay`. |
| `--fetch-timeout-ms <ms>` | `30000` | How long the reader waits for a fetch from the relay. |
| `--finality-timeout-ms <ms>` | `30000` | How long a submitter waits for its order to resolve. |
| `--poll-interval-ms <ms>` | `400` | How often the chain reader polls. |
| `--receipt-ttl-ms <ms>` | `120000` | How long, in record time, a relay receipt stays orderable; at least 1. |
| `--pruning-interval-ms <ms>` | `3600000` | How often the relay sweeps batches no order named; at least 1. |
| `--retention-ms <ms>` | `2592000000` (30 days) | How old an ordered batch must be to compact without every member's acknowledgement; at least 1. |
| `--retention-min-sequences <n>` | `100000` | The last this many sequences are never force-compacted. |

### Logging

The synchronizer takes the same five logging flags as the participant, with the default file `log/synchronizer.log`. See [Watching a running network](../guide/observing.md).

### Other

No other flag exists. The old `--lock-ttl`, counted in sequences, is replaced by `--lock-ttl-ms`.

## Admin tools

Each tool is its own binary in the workspace. All parse flags by hand and print a usage line on a bad command line. Run one with `cargo run -p <crate> --bin <name> -- <args>`, or through its `just` recipe, which passes its arguments on (`just prune-safe` and `just prune-no-wait` add the subcommand).

### altcanton-topology

Orders one topology transaction through a running synchronizer, and prints the sequence and serial it took. The synchronizer signs with the synchronizer's topology key; each `--sign` is a consenting key's file (a Solana keypair file, or `ml-dsa-65:<seed hex>`). Recipe: `just topology`. See [The topology ledger](../pieces/topology.md).

```text
altcanton-topology <synchronizer-url> add|remove member <id> [<key>] [--sign <keypair>]...
altcanton-topology <synchronizer-url> add|remove hosting <party> <host>[,<host>]... [--threshold <n>] [--sign <keypair>]...
altcanton-topology <synchronizer-url> add|remove party-key <party> <key>[,<key>]... [--threshold <n>] [--sign <keypair>]...
altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <bundle-dir> [<package-hex|component.wasm>] [--lineage <dir>] [--sign <keypair>]...
altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <package-hex|component.wasm> <source-hex> <version> [--sign <keypair>]...
altcanton-topology <synchronizer-url> add|remove domain-parameters <tolerance-seconds> <reconciliation-interval-seconds> [<scheme>[,<scheme>]...]
altcanton-topology <synchronizer-url> add domain-key <key> [--sign <keypair>]
```

Each `<host>` is a participant or `<participant>:observe|confirm|submit`. `--threshold` is how many confirming hosts (or keys) must agree; it applies to `hosting` and `party-key` only, and is 1 for a hosting and every key for a key set if absent. `--lineage` applies to `add vet` from a bundle only. `domain-parameters` sets the ledger time tolerance and the reconciliation interval together, and the signing schemes the synchronizer accepts, `ed25519` alone if left out; a scheme taken out of the set is retired for good. Over TLS use `--ca <pem>`, with `--client-cert <pem>` and `--client-key <pem>`; under `--auth` use `--token-file <path>`.

### altcanton-wallet

An external party's wallet: it keeps the party's key away from every participant, recomputes the root hash `Prepare` answers with, and signs it. Recipe: `just party`, which adds `register`.

```text
altcanton-wallet keygen [--scheme ed25519|ml-dsa-65] <keypair-file>
altcanton-wallet pubkey <keypair-file>
altcanton-wallet id <name> <keypair-file>
altcanton-wallet submit <participant-url> <keypair-file>[,<keypair-file>]... <name> --create <module>:<template> [field[:kind]=value]...
altcanton-wallet submit <participant-url> <keypair-file>[,<keypair-file>]... <name> --exercise <contract-id> <choice> [field[:kind]=value]...
altcanton-wallet reassign <participant-url> <keypair-file>[,<keypair-file>]... <name> <contract-id> <target-domain>
```

A field's kind is `int64`, `bool`, `text`, `party`, `cid`, `timestamp`, `date` or `numeric`. `--ca`, `--client-cert`, `--client-key` and `--token-file` apply to `submit` and `reassign` only.

### altcanton-parties

A client of the participant's party management service, on its `--admin-listen` address. Recipe: `just parties`. See [Allocating parties at runtime](../pieces/party-allocation.md).

```text
altcanton-parties allocate <admin-url> [<hint>] [--domain <id>] [--token-file <path>]
altcanton-parties list <admin-url> [--filter <prefix>] [--token-file <path>]
altcanton-parties get <admin-url> <party>... [--token-file <path>]
altcanton-parties id <admin-url> [--token-file <path>]
```

### altcanton-packages

A client of the participant's package management service, on its `--admin-listen` address. `upload` rebuilds a source bundle in the client and vets the package on the synchronizer unless `--no-vet` is given. Recipe: `just packages`. See [Package upload](../pieces/package-upload.md).

```text
altcanton-packages upload <admin-url> <bundle-dir> [--domain <id>] [--no-vet]
altcanton-packages upload <admin-url> <component.wasm> <source-hex> [--domain <id>] [--no-vet]
altcanton-packages validate <admin-url> <bundle-dir|component.wasm>
altcanton-packages list <admin-url>
altcanton-packages vet|unvet <admin-url> <package-hex>... [--domain <id>]
```

`--token-file <path>` may stand anywhere after the verb.

### altcanton-prune

A client of the participant's pruning service, on its `--listen` address, in plaintext only. Recipes: `just prune`, `just prune-safe` and `just prune-no-wait`. See [Pruning](../pieces/pruning.md).

```text
altcanton-prune prune <url> <offset> [--state match|match-mismatch|all]
altcanton-prune safe <url> [<before-or-at>] [--state match|match-mismatch|all]
altcanton-prune no-wait get <url>
altcanton-prune no-wait set|reset <url> <domain> <participant>...
```

`<before-or-at>` is microseconds since the epoch. `--state` is `match` by default. `--token-file <path>` may stand anywhere on the line.

### altcanton-bundle

Packs, rebuilds and verifies a guest's source bundle. It has no `just` recipe; run it with `cargo run -p altcanton-bundle --`.

```text
altcanton-bundle pack <package> <out-dir> [--repo <dir>]
altcanton-bundle source <bundle>
altcanton-bundle build <bundle> <out.wasm> [--scratch <dir>]
altcanton-bundle verify <bundle> <package-hex|component.wasm> [--scratch <dir>]
```

`--repo` is the current directory by default and `--scratch` the system temporary directory.

### Other recipes

`just token <secret file> <user> [<audience>]` prints an hour's HS256 token for a node run with `--auth unsafe-hmac256=<secret file>`. See [Authentication](../pieces/authentication.md). The demo and explorer recipes are in [Running the demos](../guide/demos.md).

## Environment variables

| Variable | Read by | What it does |
|---|---|---|
| `RUST_LOG` | both nodes and the demos | Selects the log file's level and targets; `info` if unset, with the `surrealdb` client cut to WARN. |
| `LOG_LEVEL_STDERR` | both nodes and the demos | Sets stderr's level when `--log-level-stderr` is absent; an unparseable value is refused. |
| `SURREAL_BIN` | store tests and benchmarks | Path of the `surreal` program when it is not on `PATH`. |
| `DEMO_EXPLORER` | `just demo-*-up` | `0` leaves the SurrealDB Explorer windows closed. |
| `EXPLORER_PATH` | `just explorer` | A local explorer clone to install from, every time, in place of the pinned release. |
| `SURREAL_URL`, `SURREAL_NAMESPACE`, `SURREAL_DATABASE`, `SURREAL_USERNAME`, `SURREAL_PASSWORD` | every demo (the participant demos read only `SURREAL_URL` and `SURREAL_NAMESPACE`) | Address and credentials of the SurrealDB the demo uses; the defaults are `ws://127.0.0.1:8000`, `altcanton`, `ledger`, `ledger` and `password`. |
| `STORE_PASSWORD` | the network, multi-synchronizer, multi-host and ticket demos | Password of the demo's store user; `password` by default. |
| `ALTCANTON_BENCH_SIZES`, `ALTCANTON_BENCH_STREAM` | the benchmarks | Override the benchmark sizes and the number of streamed transactions. |

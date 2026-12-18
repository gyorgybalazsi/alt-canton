#!/usr/bin/env nu
# alt-canton's dev tasks that take more than one line. The justfile runs them,
# and `nu scripts/tasks.nu --help` lists them. Every task moves to the
# repository root first, so it works from anywhere.
#
#   nu scripts/tasks.nu surreal | surreal-stop
#   nu scripts/tasks.nu solana-validator | solana-validator-stop
#   nu scripts/tasks.nu demo-up <example> <grpc|solana> | demo-stop
#   nu scripts/tasks.nu explorer <database> | explorer-stop
#   nu scripts/tasks.nu topology <args...>
#   nu scripts/tasks.nu party <args...>
#   nu scripts/tasks.nu test-contracts | lint
#   nu scripts/tasks.nu build-contracts | build-program
#   nu scripts/tasks.nu self-test

use std/assert

# The repository: this file's folder's parent, fixed when the script is parsed.
const root = path self ..

# Every demo's store: one SurrealDB server, of the version CI tests (`SURREAL_VERSION` in
# .github/workflows/ci.yml), holding one database per store. The Layer 1 and
# Layer 2 demos write `ledger`, and Layer 3 gives every participant its own database, `alice` and
# `bob`, and piece 6's demo `p1`, `p2` and `p3`. Each database has a user of its own name, which is what a node signs in as, as the
# canton-event-graph-syncer does: a node never signs in as root.
const surreal_image = "surrealdb/surrealdb:v4.1.0"
const surreal_name = "altcanton-surreal"
const surreal_port = 8000
const surreal_ns = "altcanton"
const surreal_databases = [ledger alice bob p1 p2 p3 bank organizer buyer]
const surreal_password = "password"

# SurrealDB Explorer draws a store's event graph in its Canton view. The demos open one window per
# participant, so alice's and bob's graphs sit side by side. It is installed with `cargo install`
# from its repository at a release tag into `.demo/`, as the canton-event-graph-demo repository
# installs it, and EXPLORER_PATH names a local clone to install from instead.
const explorer_git = "https://github.com/gyorgybalazsi/surrealdb-explorer"
const explorer_tag = "v0.2.0"
const demo_dir = path self ../.demo

# The demo's chain. It mirrors `surreal`: one task starts it, one stops it, and
# `demo-up ... solana` calls the first. The ledger goes under the system temporary
# directory, so `solana-validator-stop` can delete it by name.
const validator_ledger = "altcanton-demo-ledger"
const validator_rpc_port = 8899
# The validator's gossip port defaults to 8000, which `surreal` already publishes. On a Mac the two
# binds can coexist (see `loopback-listeners`), but on Linux the validator panics with "gossip_addr
# bind_to port 8000: Address already in use" and the demo waits 60 s for a slot (measured
# 2026-11-30). The test harness sets its own gossip port for the same reason.
const validator_gossip_port = 8901

# Where Agave's installer puts `solana-test-validator`. A shell that never sourced the installer's
# PATH line still finds it here.
def agave-bin [] { $env.HOME | path join .local/share/solana/install/active_release/bin }

# The ordering program's address, which `solana-validator` preloads the program at. A fourth copy of
# `altcanton_chain::ORDERING_PROGRAM_ID`, and `the_four_copies_of_the_program_address_agree`
# reads this file, so the copy cannot drift.
const ordering_program_id = "3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3"

# The guests are the workspace members whose `Cargo.toml` carries `[package.metadata.altcanton]`
# with `guest = true`; `test-contracts` and `lint` name them. A component guest also carries
# `fixture`, the name `build-contracts` gives its `.wasm`. The root `members` globs
# `example-contracts/*` and `adversarial-guests/*`, so a new guest needs no edit outside its crate.
def guest-packages [] {
    ^cargo metadata --no-deps --format-version 1 --manifest-path ($root | path join Cargo.toml)
    | from json
    | get packages
    | where {|p| ($p.metadata?.altcanton?.guest? | default false) == true }
    | sort-by name
}

def guests [] { guest-packages | get name }

# The WASM components `build-contracts` builds: the package, its library's file stem, and the
# fixture it becomes.
def components [] {
    guest-packages
    | where {|p| $p.metadata.altcanton.fixture? != null }
    | each {|p|
        let lib = ($p.targets | where {|t| "cdylib" in $t.kind })
        if ($lib | is-empty) { die $"($p.name) names a fixture but builds no cdylib" }
        { package: $p.name, crate: ($lib | first | get name), fixture: $p.metadata.altcanton.fixture }
    }
}

# Refuses a crate under a guest folder that forgot its metadata, so the omission is loud rather
# than a guest no task builds, tests or lints.
def check-guests [] {
    let missing = (
        ^cargo metadata --no-deps --format-version 1 --manifest-path ($root | path join Cargo.toml)
        | from json
        | get packages
        | where {|p|
            let rel = ($p.manifest_path | path relative-to $root)
            ($rel | str starts-with "example-contracts/") or ($rel | str starts-with "adversarial-guests/")
        }
        | where {|p| ($p.metadata?.altcanton?.guest? | default false) != true }
        | get name
    )
    if not ($missing | is-empty) {
        die $"no [package.metadata.altcanton] guest = true in: ($missing | str join ', ')"
    }
    # A component that forgot `fixture` would never be built, and CI would never look for it.
    let unnamed = (
        guest-packages
        | where {|p| ($p.targets | any {|t| "cdylib" in $t.kind }) and $p.metadata.altcanton.fixture? == null }
        | get name
    )
    if not ($unnamed | is-empty) {
        die $"a cdylib guest names no fixture: ($unnamed | str join ', ')"
    }
    # Two components with one fixture name would overwrite each other's `.wasm`; the unchecked
    # counter's name is taken by `build-contracts` itself.
    let names = (components | get fixture | append "counter_unchecked")
    let dupes = ($names | uniq --repeated)
    if not ($dupes | is-empty) {
        die $"fixture names used twice: ($dupes | str join ', ')"
    }
    # B7 of the contract boilerplate design: a guest's own source carries no `unsafe`. A macro
    # cannot add a crate attribute, so each guest's crate root must say it, among the inner
    # attributes and comments that open the file: an attribute counts only whole on one line, so a
    # string spanning lines cannot hide the line. rustc does not report the lint inside another
    # crate's macro, so no guest source may name `macro_export` either. `altcanton-bundle verify`
    # checks the same.
    let exporting = (
        guest-packages
        | where {|p|
            glob ($p.manifest_path | path dirname | path join "**/*.rs")
            | any {|f| open --raw $f | str contains "macro_export" }
        }
        | get name
    )
    if not ($exporting | is-empty) {
        die $"a guest exports a macro, whose expansion the unsafe_code lint does not reach: ($exporting | str join ', ')"
    }
    let unguarded = (
        guest-packages
        | where {|p|
            let root = ($p.targets | where {|t| ($t.kind | any {|k| $k in [lib cdylib rlib] }) } | first | get src_path)
            not (open --raw $root | lines
                | take while {|l|
                    let t = ($l | str trim)
                    $t == "" or ($t | str starts-with "//") or (($t | str starts-with "#![") and ($t | str ends-with "]") and (($t | split chars | where $it == '"' | length) mod 2 == 0))
                }
                | any {|l| ($l | str trim) == "#![forbid(unsafe_code)]" })
        }
        | get name
    )
    if not ($unguarded | is-empty) {
        die $"no #![forbid\(unsafe_code\)] at the crate root of: ($unguarded | str join ', ')"
    }
}

def die [message: string] {
    print -e $"error: ($message)"
    exit 1
}

def guest-flags [] { guests | each {|g| [-p $g] } | flatten }

# alt-canton's dev tasks; the justfile runs them, and `just` lists them.
def main [] {
    help main
}

# --- SurrealDB ---

# Starts the demos' SurrealDB server fresh, waits until it answers, and defines the namespace,
# each database and its user, as an administrator does once. **Fresh every run**: an earlier
# server is removed first, and the server keeps its data in memory, so no demo meets another run's
# records. The root login exists only inside this task; every demo signs in as a database user.
@category surrealdb
def "main surreal" [] {
    main surreal-stop
    refuse-shadowed-ports [$surreal_port]
    ^docker run -d --rm --name $surreal_name -p $"($surreal_port):8000" $surreal_image start --log warn --user root --pass root --bind 0.0.0.0:8000 memory
    print "Waiting for SurrealDB to accept connections..."
    mut ready = false
    for _ in 1..40 {
        if (^docker exec $surreal_name /surreal is-ready --endpoint http://localhost:8000 | complete).exit_code == 0 {
            $ready = true
            break
        }
        sleep 500ms
    }
    if not $ready {
        die $"SurrealDB did not become ready within 20 s; see `docker logs ($surreal_name)`"
    }
    let setup = (
        [$"DEFINE NAMESPACE IF NOT EXISTS ($surreal_ns); USE NS ($surreal_ns);"]
        | append ($surreal_databases | each {|db|
            $"DEFINE DATABASE IF NOT EXISTS ($db); USE DB ($db); DEFINE USER IF NOT EXISTS ($db) ON DATABASE PASSWORD '($surreal_password)' ROLES EDITOR;"
        })
        | str join "\n"
    )
    $setup | ^docker exec -i $surreal_name /surreal sql --endpoint http://localhost:8000 -u root -p root --hide-welcome
    print $"ready: ws://localhost:($surreal_port), namespace ($surreal_ns), databases ($surreal_databases | str join ', ')"
}

# Stops the SurrealDB started by `surreal`, and its data with it. No container to remove is not
# an error here.
@category surrealdb
def "main surreal-stop" [] {
    ^docker rm -f $surreal_name | complete | ignore
}

# Names every process that listens on loopback alone, given one `lsof` listing.
#
# **A loopback-only bind is the whole fault.** Docker publishes on the wildcard address and a
# local app — a Neo4j Desktop then, a local `surreal start` now — binds `127.0.0.1`. The two are
# different addresses, so both binds succeed and neither call errors. A client then dials
# `127.0.0.1`, the kernel prefers the more specific bind, and the connection reaches the app
# rather than the container. Measured 2026-09-20: `com.docke` held `*:7787` while `java` held
# `127.0.0.1:7687`.
#
# A wildcard listener is left alone. Docker cannot bind over it, so `docker run` refuses and
# names the port itself.
#
# **This matches on the address, never on the process name.** `lsof` truncates COMMAND to nine
# characters, so Docker reads as `com.docke`, and any name test would be guessing at that width.
#
# `lsof` prints one header line and then one line per socket, so a process on both stacks appears
# twice; `uniq` deduplicates it. `self-test` drives this with captured listings, because no test
# can arrange for a real listener.
def loopback-listeners [listing: string] {
    $listing | lines | skip 1 | each {|line|
        let fields = ($line | split row --regex '\s+' | where $it != "")
        if ($fields | length) < 2 {
            null
        } else if ($fields | skip 2 | any {|field| binds-loopback $field }) {
            $"($fields.0), pid ($fields.1)"
        } else {
            null
        }
    } | compact | uniq
}

# True for an `lsof` address field bound to loopback: `127.0.0.1:7687`, `[::1]:7687` or
# `localhost:7687`. A wildcard bind reads `*:7687`, and every other column either holds no colon
# or no digits after one.
def binds-loopback [field: string] {
    let parsed = ($field | parse --regex '^(?P<host>.*):(?P<port>[0-9]+)$')
    if ($parsed | is-empty) { return false }
    let host = $parsed.0.host
    ($host | str starts-with "127.") or $host == "[::1]" or $host == "localhost"
}

# Stops before `docker run` when a loopback-only listener already holds one of these ports. A
# machine without `lsof` skips the check.
def refuse-shadowed-ports [ports: list<int>] {
    if (which lsof | is-empty) { return }
    let held = ($ports | each {|port|
        let listing = (^lsof -nP $"-iTCP:($port)" -sTCP:LISTEN | complete).stdout
        loopback-listeners $listing | each {|who| $"    port ($port) is held by ($who)" }
    } | flatten)
    if ($held | is-empty) { return }
    die ([
        "another process already listens on a port this task publishes:"
        ...$held
        "Docker would bind it too, on the wildcard address, and neither bind would fail. A client"
        "dialling 127.0.0.1 then reaches that process rather than the container, and the demo dies"
        "with its password. Stop it and run this again."
    ] | str join "\n")
}

# --- The Solana validator ---

def validator-ledger [] { $nu.temp-dir | path join $validator_ledger }

# Starts a local solana-test-validator for the Solana ordering demo, in the background.
#
# **`--reset` and a named ledger.** The demo starts from sequence 0 every run, and the relay key
# it generates is fresh anyway, so a stale ledger would only cost disk. The program is preloaded at
# its constant address, exactly as the validator group does it, so nothing deploys and no deploy
# keypair exists.
#
# **This task does not wait for the chain; the demo does**, in `wait_for_chain`, because it is the
# consumer that must not race. So this returns before the chain is up, and the lines it prints say
# so. It needs no watchdog either, because `solana-validator-stop` is what stops it.
#
# **The output goes to a log, not `/dev/null`.** A start that fails at once (the RPC port already
# bound by a validator nothing stopped) would otherwise leave no trace, and the demo would report
# a 60 s timeout minutes later with no cause. The log sits beside the ledger, and `solana-validator-stop`
# removes both.
@category solana
def "main solana-validator" [] {
    cd $root
    # A validator left by an earlier run holds the ports and the ledger path, and the start check
    # below would find it by that path and report the new one as starting. Stop it first, as
    # `surreal` stops its predecessor.
    main solana-validator-stop
    $env.PATH = ($env.PATH | prepend (agave-bin))
    if (which solana-test-validator | is-empty) {
        die $"solana-test-validator is neither on PATH nor in (agave-bin); the demo needs Agave 4.2.2"
    }
    let ledger = (validator-ledger)
    let log = $"($ledger).log"
    let so = ($root | path join crates/altcanton-chain/tests/fixtures/altcanton_ordering.so)
    # The one job Nushell can't do: start a process that outlives it. `sh` only backgrounds it.
    (^sh -c 'exec "$@" < /dev/null > "$0" 2>&1 &' $log
        solana-test-validator --reset --quiet --ledger $ledger
        --bind-address 127.0.0.1 --rpc-port $validator_rpc_port --gossip-port $validator_gossip_port
        --ticks-per-slot 8 --bpf-program $ordering_program_id $so)
    # A validator that cannot bind its ports dies within a second or two. Say so now, with its
    # log, rather than leave the demo to time out a minute later.
    sleep 3sec
    if (^pgrep -f $ledger | complete).exit_code != 0 {
        print -e (open --raw $log | decode utf-8 | lines | last 15 | str join "\n")
        die $"solana-test-validator exited at start; see ($log) and ($ledger | path join validator.log)"
    }
    print $"solana-test-validator starting on http://127.0.0.1:($validator_rpc_port)"
    print $"Its ledger is ($ledger); `just solana-validator-stop` removes both."
}

# Stops the validator started by `solana-validator` and deletes its ledger. The pattern matches the
# ledger path, which is what makes it this demo's validator rather than any other. No validator
# to kill is not an error here.
@category solana
def "main solana-validator-stop" [] {
    let ledger = (validator-ledger)
    ^pkill -f $validator_ledger | complete | ignore
    rm -rf $ledger $"($ledger).log"
}

# --- SurrealDB Explorer ---

def explorer-bin [] { $demo_dir | path join bin surrealdb-explorer }

# Installs the explorer into `.demo/bin`, unless cargo's install record there already holds the
# pinned tag. EXPLORER_PATH reinstalls from a local clone every time, so its changes show.
def explorer-install [] {
    let local = ($env.EXPLORER_PATH? | default "")
    let record_file = ($demo_dir | path join .crates.toml)
    let record = (if ($record_file | path exists) { open --raw $record_file } else { "" })
    if ($local | is-not-empty) {
        print $"Installing SurrealDB Explorer from ($local)..."
        ^cargo install --locked --force --quiet --root $demo_dir --path $local
    } else if not ($record =~ $"surrealdb-explorer .*tag=($explorer_tag)") {
        print $"Installing SurrealDB Explorer ($explorer_tag) into ($demo_dir), once; the first build takes a few minutes..."
        ^cargo install --locked --quiet --root $demo_dir --git $explorer_git --tag $explorer_tag surrealdb-explorer
    }
}

# The explorer's settings for one demo database. It signs in as that database's own user, as the
# participant does, and the Canton view redraws every 2 s and follows the newest transaction, so
# the graph grows while the demo runs. Its MCP server stays off, because two windows would both
# want its port.
def explorer-config [db: string] {
    $"# Written by `just explorer ($db)` on every run.

[database]
server = \"ws://127.0.0.1:($surreal_port)\"
user_level = \"database\"
username = \"($db)\"
password = \"($surreal_password)\"
namespace = \"($surreal_ns)\"
database = \"($db)\"

[graph]
visualization = \"canton\"
auto_refresh = true
refresh_seconds = 2
canton_follow_newest = true
connect_results = true

[logging]
level = \"info\"
directory = \"logs\"

[mcp]
enabled = false
"
}

# The explorer's ticket purchase query in alt-canton's shapes, saved in each demo window. The
# explorer's own "Ticket purchase demo query" reads canton-event-graph-syncer's shapes, where a
# created record names its template as `template.entity_name`; alt-canton's store names it
# `template_name`, so that query finds every `Accept` but no buyer. The edges and every other field
# it reads are the same. `demo_tickets.rs` runs this one on each store.
def explorer-queries [] {
    {name: "Ticket purchase demo query (alt-canton)", query: "SELECT
    offset,
    array::first(->consequence->created[WHERE template_name = 'TicketAgreement'].create_arguments.owner) AS buyer,
    array::first(->target->created.create_arguments.price) AS price
FROM exercised
WHERE choice_name = 'Accept'
ORDER BY offset;"}
}

# Opens SurrealDB Explorer's Canton view on one demo database, in the background, and installs
# the explorer first if needed. Each database gets its own folder under `.demo/explorer`, because
# the explorer reads `config.toml` from the folder it starts in. A window this task opened earlier
# for the same database is closed first, since a fresh `surreal` leaves it holding a dead
# connection.
@category explorer
@example "bob's store" { nu scripts/tasks.nu explorer bob }
def "main explorer" [db: string = "alice"] {
    cd $root
    if $db not-in $surreal_databases {
        die $"the explorer opens one of ($surreal_databases | str join ', '), not ($db)"
    }
    explorer-install
    let dir = ($demo_dir | path join explorer $db)
    mkdir $dir
    explorer-config $db | save -f ($dir | path join config.toml)
    # Added to, never rewritten, because the explorer saves the user's own queries to the same
    # file. A window that had one before this query existed gets it added.
    let queries = ($dir | path join queries.toml)
    let saved = (if ($queries | path exists) { open $queries | get -o query | default [] } else { [] })
    let ours = (explorer-queries)
    if ($ours.name not-in ($saved | get -o name | default [])) {
        {query: ($saved | append $ours)} | to toml | save -f $queries
    }
    let pid_file = ($dir | path join pid)
    if ($pid_file | path exists) {
        ^kill (open --raw $pid_file | str trim) | complete | ignore
        rm -f $pid_file
    }
    # As with the validator, `sh` only backgrounds it, from the database's own folder. The `cd`
    # stands alone: in `cd && app &` the whole list goes to the background, so the pid file would
    # land in the repository root.
    ^sh -c 'cd "$0" || exit 1; "$1" < /dev/null > explorer.log 2>&1 & echo $! > pid' $dir (explorer-bin)
    print $"SurrealDB Explorer is opening on ($surreal_ns)/($db); its log is ($dir | path join explorer.log)"
}

# Closes every window `explorer` opened. None open is not an error here.
@category explorer
def "main explorer-stop" [] {
    ^pkill -f (explorer-bin) | complete | ignore
    let pids = (glob ($demo_dir | path join explorer * pid))
    if ($pids | is-not-empty) { rm -f ...$pids }
}

# --- Demos and admin clients ---

# One-shot for a participant example (the network, the multi-domain, the multi-host or the ticket demo): start SurrealDB
# (and with `solana` the Solana validator), open SurrealDB Explorer on each participant's
# database, build the guest fixtures, then run the example with that ordering. The explorer
# windows open before the example runs, so each graph fills in as the participant applies
# transactions. DEMO_EXPLORER=0 leaves them closed.
@category demo
@example "the network demo on the chain" { nu scripts/tasks.nu demo-up demo_network solana }
def "main demo-up" [example: string, ordering: string, mode?: string] {
    cd $root
    if $ordering not-in [grpc solana] {
        die $"the demo takes grpc or solana, not ($ordering)"
    }
    # Issue #317, Q6: the ticket demo alone runs with TLS and tokens, as `auth`.
    let mode = ($mode | default "")
    if $mode not-in ["" auth] or ($mode == "auth" and $example != "demo_tickets") {
        die $"only the ticket demo takes a mode, and only auth; not ($mode) for ($example)"
    }
    if $ordering == "solana" and $example in [demo_multihost demo_tickets] {
        die $"the ($example) demo runs on gRPC only"
    }
    # The network demo runs alice's and bob's participants, the multi-host demo three hosts, the
    # ticket demo one participant per party, and the multi-domain demo alice's.
    let stores = (match $example {
        "demo_network" => [alice bob]
        "demo_multihost" => [p1 p2 p3]
        "demo_tickets" => [bank organizer buyer]
        _ => [alice]
    })
    main surreal
    if $ordering == "solana" { main solana-validator }
    # The explorer is a view, not part of the demo: a failed install (offline, or a machine
    # without its GUI libraries) warns and the demo runs without it.
    if ($env.DEMO_EXPLORER? | default "1") != "0" {
        main explorer-stop
        try {
            for db in $stores { main explorer $db }
        } catch {|err|
            print -e $"warning: SurrealDB Explorer did not open \(($err.msg)\); the demo runs without it. `just explorer ($stores | first)` retries."
        }
    }
    main build-contracts
    let auth = (if $mode == "auth" { [--auth] } else { [] })
    ^cargo run -p altcanton-participant --example $example -- --ordering $ordering ...$auth
}

# Issue #317: prints a bearer token for a node started with `--auth unsafe-hmac256=<secret file>`,
# valid for an hour. The audience is the node's: `https://daml.com/jwt/aud/participant/<id>`, or
# `https://daml.com/jwt/aud/synchronizer/<domain>` for a synchronizer's admin service; left out,
# participant `participant1`'s. `just demo-tickets-up auth` writes its secret to `.demo/auth/secret`.
@category admin
@example "an admin token for the default domain" { nu scripts/tasks.nu token secret.txt operator https://daml.com/jwt/aud/synchronizer/default }
def "main token" [secret: path, user: string, audience?: string] {
    cd $root
    let audience = (if $audience == null { [] } else { [$audience] })
    ^cargo run -q -p altcanton-auth --example token -- $secret $user ...$audience
}

# Stops a demo and everything it started: the demo's processes, the explorer windows, SurrealDB
# and its data, and the Solana validator and its ledger. Ctrl-C stops only the demo's processes,
# because SurrealDB runs in a detached container and the validator ignores the terminal's SIGINT.
# Nothing to stop is not an error here.
@category demo
def "main demo-stop" [] {
    ^pkill -f "examples/demo_(network|multidomain|multihost|tickets)" | complete | ignore
    main explorer-stop
    main surreal-stop
    main solana-validator-stop
    print "Stopped the demo, the explorer windows, SurrealDB and the Solana validator."
}

def --wrapped topology [...args] {
    ^cargo run -q -p altcanton-sync --bin altcanton-topology -- ...$args
}

def --wrapped wallet [...args] {
    ^cargo run -q -p altcanton-participant --bin altcanton-wallet -- ...$args
}

# Piece 3, T6: orders one topology transaction through a running synchronizer. Every argument
# goes to the admin client as is.
@category admin
def --wrapped "main topology" [...args] {
    cd $root
    topology ...$args
}

# Piece 5-3, K5: an external party's wallet. `register` orders the party's key and then its
# hosting, the party's key consenting to both and the participant's key to the hosting. The key
# comes first, because a party key cannot follow a hosting. Every other form goes to the wallet
# as is.
@category admin
def --wrapped "main party" [...args] {
    cd $root
    if ($args | length) == 6 and $args.0 == "register" {
        let url = $args.1
        let name = $args.2
        let file = $args.3
        let participant = $args.4
        let participant_key = $args.5
        let key = (wallet pubkey $file | str trim)
        let id = (wallet id $name $file | str trim)
        topology $url add party-key $id $key --sign $file
        topology $url add hosting $id $participant --sign $participant_key --sign $file
        print $"($id) is hosted on ($participant), and only its own key can submit for it"
    } else {
        wallet ...$args
    }
}

# Issue #315: a participant's party management service, on its `--admin-listen` address. Every
# argument goes to the client as is.
@category admin
def --wrapped "main parties" [...args] {
    cd $root
    ^cargo run -q -p altcanton-participant --bin altcanton-parties -- ...$args
}

# Issue #315, stage P3: a participant's package management service, on its `--admin-listen`
# address. Every argument goes to the client as is; `upload` rebuilds a bundle before it sends it.
@category admin
def --wrapped "main packages" [...args] {
    cd $root
    ^cargo run -q -p altcanton-participant --bin altcanton-packages -- ...$args
}

# Issue #254: prune a participant's history, on its `--listen` address.
@category admin
def --wrapped "main prune" [...args] {
    cd $root
    ^cargo run -q -p altcanton-participant --bin altcanton-prune -- prune ...$args
}

# Issue #254: the largest offset a prune of the participant may reach.
@category admin
def --wrapped "main prune-safe" [...args] {
    cd $root
    ^cargo run -q -p altcanton-participant --bin altcanton-prune -- safe ...$args
}

# Issue #254: the counter-participants whose commitments a prune does not wait for.
@category admin
def --wrapped "main prune-no-wait" [...args] {
    cd $root
    ^cargo run -q -p altcanton-participant --bin altcanton-prune -- no-wait ...$args
}

# --- Builds, tests and lints ---

# The guests are root workspace members, so `cargo test --workspace` runs these tests too. Each
# one pins the code refs the host registers. `token-lib` and `disclosure-lib` are plain libraries
# rather than components, and they are where their packages' templates live; `token` and `market`
# are the components that cross the package boundary, and `disclosure` is the component the
# Layer 3 demo drives.
@category build
def "main test-contracts" [] {
    cd $root
    check-guests
    ^cargo test ...(guest-flags)
}

# Both lines run at `-D warnings`, because `cargo clippy` exits 0 on warnings: three unused
# imports once shipped from a guest when no lint line reached the guests. The workspace line
# reaches every crate and every guest; it carried pre-existing warnings until 2026-11-30, when
# the last four went. The second line lints the Anchor programs. They are a workspace of their own,
# so the first line never reaches them.
@category build
def "main lint" [] {
    cd $root
    check-guests
    ^cargo clippy --workspace --all-targets -- -D warnings
    ^cargo clippy --manifest-path solana-programs/ordering/Cargo.toml --workspace --all-targets -- -D warnings
}

# Runs the Kani proofs (issue #474): every `#[kani::proof]` in the three crates that hold one, or
# only those whose name contains `filter`. A proof holds for every input within its bound, so a
# run either proves it or prints a counterexample. The book's "Formal verification" chapter says
# what each proves. Kani builds into `target/kani`, apart from cargo's own builds, with the
# nightly that `cargo kani setup` installed, so the toolchain pin does not apply to it.
@category check
def "main verify" [filter: string = ""] {
    cd $root
    let crates = [altcanton-contract altcanton-model altcanton-validation]
    let packages = $crates | each {|c| [-p $c] } | flatten
    let harness = if ($filter | is-empty) { [] } else { [--harness $filter] }
    ^cargo kani ...$packages ...$harness
}

# Checks the Quint model of the confirmation protocol (issue #477) under `formal/model/`. Each row
# names a configuration module of `configs.qnt`, what is checked, and what must come out: `ok`
# (the property holds in every reachable state, or for liveness in every behaviour) or a property
# that must be violated (a sabotage row, or an expected failure the code still has). A row whose
# result differs fails the recipe, so a sabotage that stops breaking its property is caught like a
# property that breaks. `ci`, the default, takes about twenty-five minutes; `full` adds the rows that take
# minutes each. Quint is installed with Bun from `formal/model/bun.lock`, never npm, and downloads
# the checker it drives on first use into `~/.quint`, which needs Java 17 or newer.
@category check
def "main model" [set: string = "ci"] {
    cd $"($root)/formal/model"
    ^bun install --frozen-lockfile
    let ci = [
        [main                  check     expect];
        [spend                 Safety    ok]
        [agree                 Safety    ok]
        [spend                 liveness  ok]
        [agree_e5              Agreement violated]
        [spend_sabLateCount    Validity  violated]
        [spend_sabNoCheck8     NoDoubleSpend violated]
        [spend_sabWriteFailed  LocalSoundness violated]
        [spend_sabDeadlineEq   Safety    ok]
        [spend3_sabReleaseAny  NoDoubleSpend violated]
        [agree_sabAnyApprove   Validity  violated]
        [agree_sabLateCount    Validity  violated]
        [agree_sabWriteFailed  LocalSoundness violated]
        [agree_sabReplayFlip   OneOutcome violated]
        [agree_sabNoticeFirst  Agreement violated]
        [replay                Safety    ok]
        [replay                liveness  ok]
        [replay_sabIgnoreNotice LocksReleased violated]
        [replay_sabIgnoreNotice liveness violated]
        [spend3                simulate  ok]
        [multi                 Safety    ok]
        [multi2                simulate  ok]
        [multi_sabFirstHost    Validity  violated]
        [multi_sabNoOverrule   Agreement violated]
        [multi2_sabNoOvrLock   simulate:NoDoubleSpend violated]
        [byz                   Agreement violated]
        [e4                    Safety    ok]
        [e4                    NoOutvotedDiscard violated]
        [e1                    Safety    ok]
        [e1                    liveness  violated]
        [commit1               Commit    ok]
        [commit2               Commit    ok]
        [commit1               NoUnsafeApprove violated]
        [commit1               NoVetoAtAll violated]
        [commit1               NoMinorityVeto violated]
        [commit1               NoMajorityVeto violated]
        [commit1_sabFirstHost  Safe      violated]
        [commit1_sabFirstHost  Validity  violated]
        [commit1_sabRejectAny  NoVeto    violated]
    ]
    let full = [
        [main                  check     expect];
        [spend3                Safety    ok]
        [agree                 liveness  ok]
        [agree_sabDeadlineEq   Safety    ok]
        [agree_sabIgnoreNotice LocksReleased violated]
        [agree_sabIgnoreNotice liveness  violated]
        [multi                 liveness  ok]
        [byz                   SafetyButAgreement ok]
        [multi3                Safety    ok]
    ]
    let rows = match $set {
        "ci" => $ci
        "full" => ($ci | append $full)
        _ => { error make { msg: $"unknown set ($set): use ci or full" } }
    }
    let results = $rows | each {|row|
        let args = match $row.check {
            "liveness" => [verify configs.qnt --backend=tlc $"--main=($row.main)" --temporal=EveryRequestSettles]
            $c if ($c | str starts-with "simulate") => {
                # `simulate` checks Safety; `simulate:<invariant>` names another.
                let inv = $c | str replace "simulate" "" | str trim --left --char ":" | default --empty "Safety"
                [run configs.qnt $"--main=($row.main)" $"--invariant=($inv)" --max-samples=20000 --max-steps=40 --seed=477]
            }
            _ => [verify configs.qnt --backend=tlc $"--main=($row.main)" $"--invariant=($row.check)"]
        }
        let started = date now
        let out = ^bun --bun x quint ...$args | complete
        let took = (date now) - $started
        let text = $out.stdout + $out.stderr
        let got = if ($text | str contains "[ok] No violation found") { "ok" } else if ($text | str contains "[violation]") { "violated" } else { "error" }
        let steps = ($text | lines | where {|l| $l =~ '^State [0-9]+:' } | length) - 1
        let states = $text | lines | where {|l| $l =~ 'distinct states found, 0 states left' } | last 1
            | each {|l| $l | parse --regex '(?<n>[0-9]+) distinct' | get n.0 } | get 0? | default ""
        let pass = $got == $row.expect
        print $"(if $pass { 'pass' } else { 'FAIL' })  ($row.main) ($row.check): ($got), expected ($row.expect); ($took | format duration sec)(if $steps > 0 { $', trace of ($steps) steps' } else { '' })(if $states != '' { $', ($states) states' } else { '' })"
        if not $pass { print ($text | lines | last 40 | str join "\n") }
        { main: $row.main, check: $row.check, pass: $pass }
    }
    let failed = $results | where pass == false
    if ($failed | is-not-empty) {
        error make { msg: $"($failed | length) of ($results | length) model rows did not come out as expected" }
    }
}

# Replays random traces of the Quint model against the Rust it stands for (issue #499):
# `altcanton-sync`'s `tests/model_conformance.rs` drives the mediator's `Aggregator` and each
# participant's `LockRegistry` through every step of a trace of `configs.qnt`'s `agree`,
# `spend3`, `multi` and `multi3`, and fails when their state differs from the model's. quint-connect calls `quint` from
# PATH, so `formal/model/bin`, which runs the Bun install's Quint, goes first on it.
@category check
def "main model-conformance" [] {
    cd $"($root)/formal/model"
    ^bun install --frozen-lockfile
    cd $root
    with-env { PATH: ($env.PATH | prepend $"($root)/formal/model/bin") } {
        # One test at a time: on a cold `~/.quint`, two Quint processes download its
        # evaluator into the same folder at once, and one of them fails (CI, 2026-12-15).
        ^cargo test -p altcanton-sync --test model_conformance -- --ignored --test-threads=1
    }
}

# Builds the example-contract WASM components and copies them into the execution crate's test
# fixtures.
#
# The guests are root workspace members, so each build lands in the root `target/`. A guest is
# `no_std`, so it is built for `wasm32-unknown-unknown`, the target with no WASI under it. The
# `wasm32-wasip3` target cannot link one: its startup object needs wasi-libc's symbols (measured
# 2026-11-30). The toolchain's `wasm-component-ld`, named as the linker, makes the component, so a
# plain `cargo build` still produces each fixture. Count the `Compiling <crate>` lines to see that
# a build ran.
#
# `overflow-checks` makes an `i64` overflow trap, as Daml's `Int` overflow fails a transaction,
# where a release build would otherwise wrap silently (#215, D4).
#
# The fixtures are built stripped. Rust's mangled symbol names carry a per-crate hash that Cargo
# derives from, among other inputs, the host in `rustc -vV`. So a Mac and the Linux container
# built different bytes from the same commit, under the same pin, with no local path in either
# (all six fixtures, measured 2026-11-14). Stripping drops the wasm name section that holds those
# names. The workspace's release profile stays as it is, so only this build strips.
@category build
def "main build-contracts" [] {
    cd $root
    check-guests
    ^rustup target add wasm32-unknown-unknown
    let fixtures = "crates/altcanton-execution/tests/fixtures"
    mkdir $fixtures
    # The toolchain's own component linker. It links the core module and wraps it as a component
    # from the type section wit-bindgen embeds, so no separate tool is needed.
    let host = (^rustc -vV | lines | where ($it | str starts-with "host: ") | first | str replace "host: " "")
    let linker = ([(^rustc --print sysroot | str trim) lib rustlib $host bin wasm-component-ld] | path join)
    # A panic location in a dependency, `dlmalloc`'s among them, names its source file under Cargo's
    # home, which differs from machine to machine. Remapped, every machine writes `/cargo`.
    let cargo_home = ($env.CARGO_HOME? | default ($env.HOME | path join .cargo) | path expand)
    # With `rust-src` installed, std code inlined into a guest names its source under the local
    # sysroot, `/root/.rustup/...` on one machine and `/home/runner/.rustup/...` on another. Since
    # the panic handler formats its message (#226), every guest compiles such code. Remapped to the
    # `/rustc/<commit>` prefix rustc itself writes without `rust-src`, every machine writes the same.
    let rust_src = ([(^rustc --print sysroot | str trim) lib rustlib src rust] | path join)
    let rustc_commit = (^rustc -vV | lines | where ($it | str starts-with "commit-hash: ") | first | str replace "commit-hash: " "")
    let rustflags = $'target.wasm32-unknown-unknown.rustflags=["--remap-path-prefix=($cargo_home)=/cargo", "--remap-path-prefix=($rust_src)=/rustc/($rustc_commit)"]'
    # A `RUSTFLAGS` in the environment would make cargo ignore the target's `rustflags`, and the
    # remap with them, so the build runs without it.
    hide-env -i RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
    for component in (components) {
        (^cargo build --release --target wasm32-unknown-unknown -p $component.package
            --config $'target.wasm32-unknown-unknown.linker="($linker)"'
            --config $rustflags
            --config 'profile.release.strip="symbols"'
            --config 'profile.release.overflow-checks=true')
        cp $"target/wasm32-unknown-unknown/release/($component.crate).wasm" $"($fixtures)/($component.fixture).wasm"
    }
    # `counter` once more with `overflow-checks` off: the build an author who forgot the flag
    # would ship. `Int` covers that author. A hostile one can still compute after `Int::get`,
    # which only verified builds (O2) close.
    # `tests/overflow.rs` runs it and expects `Int`'s own check to trap all the same, which is the
    # point of `Int` (overflow guarantee design, O1).
    (^cargo build --release --target wasm32-unknown-unknown -p counter-guest
        --config $'target.wasm32-unknown-unknown.linker="($linker)"'
        --config $rustflags
        --config 'profile.release.strip="symbols"'
        --config 'profile.release.overflow-checks=false')
    cp "target/wasm32-unknown-unknown/release/counter_guest.wasm" $"($fixtures)/counter_unchecked.wasm"
}

# Builds the ordering program and its test probe with Anchor, and copies both `.so` files into the
# chain crate's fixtures.
#
# A task of its own: no other task runs this build, so no second silent fixture rewrite exists,
# and only this one needs avm's anchor-cli 1.2.0, Agave 4.2.2 and platform-tools v1.57. Both `.so`
# files are committed, because the build reproduces byte for byte (measured 2026-09-15).
#
# The PATH prefix is there for two programs. avm installs its `anchor` proxy in Cargo's bin
# directory, which `cargo xtask` found because rustup's `cargo` proxy put that directory on the
# PATH of every process it started, and a shell started by `just` does not get it (`Command
# \`anchor\` not found`, 2026-11-30). And the proxy calls `agave-install`, so a shell without
# Agave's bin directory fails the build. `--ignore-keys` silences a warning about the deploy
# keypair `anchor build` writes to `target/deploy`. Nothing deploys these programs: a test loads
# the `.so`.
#
# `RUSTUP_TOOLCHAIN` is removed because rustup sets it for every process a `cargo` or `rustup`
# proxy starts, and anchor-lang-idl 0.1.4's IDL build then runs `cargo` with the literal argument
# `+{toolchain}`, a missing `format!` (`build.rs`, `fn build`). Without it the IDL build reads
# `rust-toolchain.toml`.
@category build
def "main build-program" [] {
    cd $root
    do {
        cd solana-programs/ordering
        let cargo_home = ($env.CARGO_HOME? | default ($env.HOME | path join .cargo) | path expand)
    # A `RUSTFLAGS` in the environment would make cargo ignore the target's `rustflags`, and the
    # remap with them, so the build runs without it.
    hide-env -i RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
        $env.PATH = ($env.PATH | prepend [
            (agave-bin)
            ($cargo_home | path join bin)
            ($env.HOME | path join .avm/bin)
        ])
        if (which anchor | is-empty) {
            die "anchor is not on PATH, nor in Cargo's bin directory or ~/.avm/bin; install avm and anchor-cli 1.2.0"
        }
        hide-env --ignore-errors RUSTUP_TOOLCHAIN
        ^anchor build --ignore-keys
    }
    let fixtures = "crates/altcanton-chain/tests/fixtures"
    mkdir $fixtures
    for so in [altcanton_ordering altcanton_ordering_probe] {
        cp $"solana-programs/ordering/target/deploy/($so).so" $"($fixtures)/($so).so"
    }
}

# --- The scripts' own checks ---

# Captured from `lsof -nP -iTCP:7687 -sTCP:LISTEN` on 2026-09-20, with a Neo4j Desktop instance
# running. It is the listener that breaks the demo.
const desktop = "COMMAND     PID          USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME
java       9356 gyorgybalazsi  783u  IPv6 0xdff7570450618055      0t0  TCP 127.0.0.1:7687 (LISTEN)"

# Captured the same day from `lsof -nP -iTCP:7787 -sTCP:LISTEN`, with `docker run -p 7787:7687
# neo4j:5` publishing. **`lsof` truncates COMMAND to nine characters**, so the name reads
# `com.docke`, which is why nothing here matches on the process name.
const docker = "COMMAND     PID          USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME
com.docke 83849 gyorgybalazsi  285u  IPv6 0xb409e91e76661a36      0t0  TCP *:7787 (LISTEN)"

# Checks the loopback-listener parser against captured `lsof` listings.
@category check
def "main self-test" [] {
    # A loopback listener is named with its pid.
    assert equal (loopback-listeners $desktop) ["java, pid 9356"]
    # A wildcard listener is ignored.
    assert equal (loopback-listeners $docker) []
    # A free port names nobody.
    assert equal (loopback-listeners "") []
    # A dual-stack process gets one `lsof` line per stack. Reporting it twice would read as two
    # programs fighting over one port.
    let both = $"($desktop)\njava       9356 gyorgybalazsi  784u  IPv4 0x18540ff00fd14e33      0t0  TCP 127.0.0.1:7687 \(LISTEN\)"
    assert equal (loopback-listeners $both) ["java, pid 9356"]
    # The IPv6 loopback renders as `[::1]`, not `127.0.0.1`.
    let six = "COMMAND     PID          USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME\nnode       4242 gyorgybalazsi   23u  IPv6 0x0000000000000001      0t0  TCP [::1]:7574 (LISTEN)"
    assert equal (loopback-listeners $six) ["node, pid 4242"]
    print "self-test: 5 checks passed"
}

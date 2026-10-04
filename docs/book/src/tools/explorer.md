# Ledger explorer

> **Not yet merged.** The ledger explorer lives in draft pull request
> [#202](https://github.com/gyorgybalazsi/alt-canton/pull/202), on the branch
> `claude/ledger-graph-visualizer-734f7h`. Nothing on this page exists on `main` yet, and details
> may change before it merges.

The ledger explorer draws one participant's ledger as an interactive graph in your browser. You
can filter it by kind, domain, party, template and contract status, click any node to read it,
and create contracts or exercise choices on active ones, all through the participant's normal
submission service. It replaces writing Cypher in the Neo4j browser and writing a gRPC client just
to try a choice.

## Running it

One command builds the explorer, starts the Layer 3 demo, and serves the explorer against alice's
participant:

```sh
cargo xtask explorer-up            # gRPC ordering
cargo xtask explorer-up solana     # ordering on a local Solana validator
```

Open http://127.0.0.1:8090 once it prints the address. The first run installs `wasm-bindgen-cli`
at the version the UI pins, if your PATH lacks it. Press **Ctrl-C** to stop the explorer and the
demo and remove the databases (and the validator after a solana run). The processes' JSON events
go to `target/explorer-up/demo.log` and `target/explorer-up/explorer.log`. If the task was killed
outright and could not clean up, run:

```sh
cargo xtask explorer-down
```

To point the explorer at a participant you started yourself, build the UI once and run the bridge
with that participant's details:

```sh
cargo xtask build-explorer
cargo xtask explorer --node <participant-id> --store-uri <neo4j-uri> --store-pass <password> \
    --participant <submission-url> --component <package>=<path-to-wasm>
```

| Flag | Meaning | Default |
|---|---|---|
| `--node` | The participant's id, as its hosting transactions name it | required |
| `--store-uri` | That participant's own Neo4j | required |
| `--participant` | Its submission service | required |
| `--store-user`, `--store-pass` | Neo4j login | `neo4j`, `neo4j` |
| `--listen` | Where to serve | `127.0.0.1:8090` |
| `--component` | A contract package the participant runs, repeatable | none |
| `--catalog` | A choice catalog file replacing the built-in one | the example packages |
| `--ui` | The built UI directory | `explorer-ui/dist` |

Against the Layer 3 demo, alice is `--node alice-node --store-uri neo4j://127.0.0.1:7787
--store-pass password`, with the submission URL the demo prints and
`--component disclosure=crates/altcanton-execution/tests/fixtures/disclosure.wasm`.

## The graph

![The explorer fitted to alice's ledger after the Layer 3 demo: topology transactions on the left, one column per transaction, archived contracts struck through, red lines for consumption](img/explorer-fit.png)

The page has three parts: filters on the left, the graph in the middle, and details on the right.
The header names the participant, counts the nodes shown, and offers **Refresh**, **Fit** and an
**auto-refresh** toggle (on by default, every 2.5 seconds), so new transactions appear as they
commit.

Each transaction gets a column, in the order its domain sequenced it, with its tree drawn
downwards. Columns wrap like text, so a long ledger fills the screen. Every node is a box coloured
by kind:

| Kind | What it is |
|---|---|
| Transaction | A transaction's root, labelled with its offset and submitter |
| Created | A contract; struck through and faded once archived |
| Exercised | A choice exercised on a contract, labelled with choice and template |
| Fetched | A read of a contract inside a transaction |
| Reassignment | A contract moving between domains |
| TopologyTransaction | A change to members, hostings or party keys |
| Party | A party this ledger names |

A solid red line means an exercise **consumed** a contract; a dashed line points an exercise at its
**target**. Drag to pan, scroll to zoom, and click the background to clear a selection.

What you see is **one participant's projection**, never the whole ledger. A party hosted elsewhere
appears only where this participant witnessed it.

## Filtering

| Filter | Effect |
|---|---|
| Node kinds | Show or hide each kind; **events** and **topology** are one-click presets |
| Domains | Appears when the participant uses more than one domain |
| Party | Only what one party is involved in; parties hosted here are marked |
| Template | Only contracts and exercises of one template |
| Contracts | **all**, **active** or **archived** |
| Search | Free text over contract ids, choices and parties |

A transaction stays visible while anything under it matches, so a matching event never loses the
root that says where it sits. **Reset filters** brings everything back.

The **topology** preset shows the parties beside the transactions that admitted the participants,
hosted each party, and gave carol, an external party, her own key (see the last screenshot below).

## Exercising a choice

Click an active contract and the details panel lists its fields, payload and edges, and every
choice the catalog gives its template. Pick a choice, fill in its arguments (parties and contract
ids are offered from the graph), choose who to **act as**, and press **Exercise**. The panel shows
who controls the choice, asked of the contract's own code, before you submit.

![Selecting an active Shared contract: the Archive choice, controlled by alice, ready to exercise as alice](img/explorer-choice.png)

The participant interprets, orders and confirms the request exactly as it would any client's. Its
answer appears in the panel: the outcome, the domain, and the sequence numbers of the request and
its verdict.

![After the exercise: APPLIED at sequence 51, the verdict at 53, and the contract now archived](img/explorer-exercised.png)

A refusal is shown just as plainly. Below, exercising `Reveal` as carol fails, because carol is an
external party: only her own wallet can sign for her, so her participant will not submit in her
name.

![The topology preset, with alice, bob and carol beside their member, hosting and party-key transactions, while the participant refuses a Reveal submitted as the external party carol](img/explorer-topology.png)

The **Create a contract** panel, shown when nothing is selected, creates a contract of any catalog
template as a party this participant hosts, so a ledger whose contracts are all archived still has
something to exercise.

## The choice catalog

Contracts do not publish a list of their choices, so the explorer reads a catalog: a JSON file of
templates, their fields, and their choices. One for the example packages (`counter`, `iou`,
`disclosure`, `token`, `market`) is built in, and `--catalog` replaces it. At startup the explorer
checks every entry against the contract components given with `--component`, and drops any choice
the code does not confirm, so a stale catalog shows fewer choices rather than offering one the
participant would reject. Without `--component`, the catalog is served unchecked and the
controllers line is unavailable.

## How it fits together

```text
  browser                         altcanton-explorer                 participant
 ┌──────────────┐  JSON over HTTP ┌──────────────────────┐  read  ┌──────────────┐
 │ explorer-ui  │ ──────────────▶ │ axum bridge          │ ─────▶ │ Neo4j store  │
 │ (Dioxus,     │ /api/graph      │  - store_graph read  │        └──────────────┘
 │  WASM)       │ /api/catalog    │  - catalog check     │  gRPC  ┌──────────────┐
 │              │ /api/exercise   │  - forwards commands │ ─────▶ │ Submission   │
 └──────────────┘ /api/create     └──────────────────────┘        │ service      │
                                                                   └──────────────┘
```

A browser cannot speak the participant's gRPC, and the participant has no read API, so a small
bridge, `altcanton-explorer`, stands between them. It reads the participant's database directly,
forwards each create or exercise as one `SubmitCommands` call, and serves the page. It holds no
ledger logic and no keys. The page itself, `explorer-ui/`, is a Dioxus app compiled to WASM, and
both sides share their JSON types through `altcanton-explorer-api`.

## Further reading

- [Pull request #202](https://github.com/gyorgybalazsi/alt-canton/pull/202), the explorer's draft PR
- [crates/altcanton-explorer/src/lib.rs](https://github.com/gyorgybalazsi/alt-canton/blob/claude/ledger-graph-visualizer-734f7h/crates/altcanton-explorer/src/lib.rs) (on the PR branch)
- [crates/altcanton-explorer/catalogs/examples.json](https://github.com/gyorgybalazsi/alt-canton/blob/claude/ledger-graph-visualizer-734f7h/crates/altcanton-explorer/catalogs/examples.json) (on the PR branch)
- [explorer-ui/src/main.rs](https://github.com/gyorgybalazsi/alt-canton/blob/claude/ledger-graph-visualizer-734f7h/explorer-ui/src/main.rs) (on the PR branch)
- [Watching a running network](../guide/observing.md)

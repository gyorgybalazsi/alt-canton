# Contributing to alt-canton

Thank you for your interest. alt-canton is a proof of concept that re-implements the Canton ledger
model in Rust. Bug reports and feature requests are welcome, as issues. **We do not accept pull
requests from outside the project**: open an issue instead, and we will take it from there.

## Ask, report or propose

[GitHub issues](https://github.com/gyorgybalazsi/alt-canton/issues) are the project's only
backlog. Open one to:

- **report a bug**: what you ran, what you expected, and what happened, with the log lines (a
  node started by hand writes its log to `log/<node>.log`, and a demo to `.demo/log/<demo>.log`; see [Watching a running network](docs/book/src/guide/observing.md));
- **report a difference from Canton**: the behaviour, and the Canton documentation page or source
  file that shows Canton does otherwise;
- **request a feature**: the problem it solves, and how Canton handles it, if it does.

A change too large to describe in an issue gets a design document first, under
`docs/design/<issue number>-<short-name>.md`, which we write and merge before any code.

## Build and test

To reproduce a bug before you report it, you need the Rust toolchain that
[`rust-toolchain.toml`](rust-toolchain.toml) pins (rustup installs it), [just](https://github.com/casey/just), [Nushell](https://www.nushell.sh) 0.117 or
newer, and the SurrealDB 4 `surreal` program for the store tests.
[Getting started](docs/book/src/guide/getting-started.md) has the full list.

```sh
cargo build --workspace
just lint              # clippy at -D warnings, the guest crates included
just build-contracts   # rebuild the example contracts into the committed fixtures
```

Run the test suite in its five local groups, as CI does; [`CLAUDE.md`](CLAUDE.md) lists them, the
two Solana groups, and why the suite is split.

## Code derived from Canton

Our rule is **reimplement, never port**. Where logic derives from Canton, which is Apache-2.0 like
this repository, the code names the Canton file, the symbol and the date its source was read, and
[`NOTICE`](NOTICE) credits Canton. A decision whose reason is absent from Canton's code is not
adopted from it.

## How the documentation is written

The documentation is [the alt-canton book](docs/book/src/SUMMARY.md), an mdBook under
`docs/book/src/`. Preview it with `just docs serve`. We follow these conventions, so a report that
a page breaks one is welcome too:

- **Put a page where its reader looks.** The book has four kinds of page: the *Guide* walks a
  reader through doing something, *Concepts* and *Theory* explain why, *Features* describe one
  feature each, and *Reference* is for looking things up. Do not mix them in one page.
- **Use Canton's vocabulary** as [Canton's documentation](https://docs.canton.network) and its
  [glossary](https://docs.canton.network/overview/understand/glossary) define it, and say so
  where alt-canton departs from it. Add a new term to the
  [glossary](docs/book/src/reference/glossary.md).
- **Explain jargon at first use**, in brackets: "an input contract (a contract the transaction
  exercises or fetches)".
- **"We" made the decisions; alt-canton does the work.** "We follow Canton's voting rule";
  "alt-canton rejects the view".
- **Lead with the answer.** Open a page with what the feature does and for whom, then how it
  works, then how it compares with Canton, then its limits.
- **Every claim is checkable.** Name the flag, the type or the test. A number comes with how it was
  measured.
- **Short sentences, active voice, present tense.** Describe the system as it behaves now. History
  belongs in `CHANGELOG.md` and the design documents.
- **Plain relative links**, never `[[wikilinks]]`, so links work in mdBook, on GitHub and in
  Obsidian alike. Link to source code with an absolute GitHub URL. CI fails on a link to a file
  that does not exist (`just check-links`).

## Licence

The repository is licensed under the [Apache License 2.0](LICENSE).

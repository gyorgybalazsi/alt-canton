# Writing these docs

This book is an [mdBook](https://rust-lang.github.io/mdBook/) under `docs/book/`. Each page is a Markdown file in `docs/book/src/`, and `docs/book/src/SUMMARY.md` sets the table of contents. A page that is not listed there is not built.

## Preview and build

Install mdBook once, then preview with live reload:

```sh
cargo install mdbook --version ^0.4 --locked
cargo xtask docs serve      # http://localhost:3000
```

`cargo xtask docs` builds the static site into `docs/book/book/`, which git ignores.

## Publishing

The workflow in `.github/workflows/docs.yml` builds the book on every push to `main` that touches `docs/`, and deploys it to GitHub Pages. On a pull request it only builds, so a broken page or a missing `SUMMARY.md` entry shows as a failed check before merge.

## Conventions

- **Describe what the code does now.** A design records intent at the time it was written; a chapter here records the current behaviour. When the two differ, follow the code and, if the difference matters, say so.
- **Change the page in the same pull request as the behaviour.** A pull request that changes what a feature does updates its chapter.
- **Link to sources with absolute GitHub URLs** (`https://github.com/gyorgybalazsi/alt-canton/blob/main/<path>`), so a link works both on the site and when the Markdown is read on GitHub.
- **Keep one source for long references.** The contract language page includes `docs/contract-language.md` with `{{#include}}` rather than copying it, so that file stays the one to edit.
- **Diagrams are text.** Use fenced `text` blocks for ASCII diagrams; they need no plugin and diff cleanly.
- **Lead each page with what it covers**, in two or three sentences, and end it with a *Further reading* list.

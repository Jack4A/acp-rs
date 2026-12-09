# Agent SDK documentation website

Sources for the Chinese documentation published at <https://jack4a.github.io/acp-rs/>.
The generated site is committed under `docs/` and published with GitHub Pages from
`main /docs`. Do not edit these generated files directly:

- `docs/index.html`
- `docs/app.mjs`, `docs/search.mjs`, `docs/style.css`
- `docs/content.json`, `docs/guide.md`, `docs/sdk-guide.md`, `docs/coverage.json`

`docs/sdk-guide.md` is the Markdown guide linked from the repository README.

Run commands from the repository root:

```sh
node website/build.mjs
node website/check.mjs
node website/serve.mjs
# Open http://127.0.0.1:4387
```

`content.mjs` is the single source for website pages and `docs/guide.md`.
`api-index.json` contains public API signatures. Refresh it from three sibling
checkouts (`acp-rs`, `acp-ts`, `acp-py`) with:

```sh
python3 website/sync-api.py --sdk . --ts ../acp-ts --py ../acp-py
```

To compile-check code snippets without starting an Agent or using a model:

```sh
node website/verify-examples.mjs . ../acp-ts
CARGO_TARGET_DIR="$PWD/target/docs-examples" \
  cargo check --manifest-path website/.local/examples/rust/Cargo.toml
```

Requirements: Node.js 22, Rust 1.88+, Python 3 and TypeScript installed in the
`acp-ts` checkout with `npm ci --ignore-scripts`. Pages has no runtime service,
external fonts, analytics, model calls, credentials or tracking scripts.

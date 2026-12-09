# Publish the SDK packages

The source is maintained in three independent GitHub repositories:

| Language | Repository | Registry package | Import |
| --- | --- | --- | --- |
| Rust | [Jack4A/acp-rs](https://github.com/Jack4A/acp-rs) | `acp-rs` | `acp_rs` |
| JavaScript/TypeScript | [Jack4A/acp-ts](https://github.com/Jack4A/acp-ts) | `@jack4a/acp-ts` | `@jack4a/acp-ts` |
| Python | [Jack4A/acp-py](https://github.com/Jack4A/acp-py) | `acp-local-py` | `acp_py` |

Publishing GitHub source, a Git tag or a Release does not publish any registry package. Registry publication is a separate explicit step in each manual workflow.

## Rust SDK: crates.io

Package: `acp-rs`, version `0.1.0`. The optional `agent-acp` executable prepares native agent runtimes; applications use `cargo add acp-rs` rather than installing the CLI.

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --all-targets --locked
cargo test --doc --locked
cargo publish --registry crates-io --dry-run --locked
cargo publish --registry crates-io --locked
```

Validate fresh consumers with `cargo add acp-rs@0.1.0` and `use acp_rs::Agent;`. Registry credentials belong in the maintainer's local terminal, never source, logs or chat.

## JS/TS SDK: npm

Develop and release from the [acp-ts repository](https://github.com/Jack4A/acp-ts):

```sh
npm ci --ignore-scripts
npm run build
npm test
npm run typecheck
npm pack
```

Its release workflow builds/tests macOS and glibc Linux on x64/arm64, assembles all four addons and creates the `jack4a-acp-ts-<version>.tgz` archive. Local packs can contain only the host platform; release checks reject an incomplete bundle.

After review and local npm authentication:

```sh
npm publish --dry-run --registry=https://registry.npmjs.org/
npm publish --access public --registry=https://registry.npmjs.org/
```

Consumers then run `npm install @jack4a/acp-ts`. The package exports an in-process SDK and has no CLI entry, postinstall script or binary download step.

## Python SDK: PyPI

Develop and release from the [acp-py repository](https://github.com/Jack4A/acp-py). Distribution: `acp-local-py`; import: `acp_py`. Native PyO3 wheels use CPython 3.10+ stable ABI.

```sh
python -m pip install 'maturin==1.16.0' mypy twine
cargo fetch --locked
python scripts/binding_notices.py acp-rs-python python/acp_py/THIRD-PARTY-NOTICES.txt
maturin build --release --locked --out dist
python -m pip install --no-deps dist/*.whl
python -m unittest discover -s python/tests -v
python -m mypy
maturin sdist --out dist
python -m twine check dist/*.whl dist/*.tar.gz
```

Its release workflow builds one abi3 wheel per macOS/Linux x64/arm64 target. Publish only Python artifacts, not Cargo/npm archives:

```sh
python -m twine upload dist/*.whl dist/*.tar.gz
```

Verify `pip install acp-local-py==0.2.0` in a clean environment after publication. A matching wheel needs no Rust compiler. A source distribution still needs Rust and network access to crates.io and the pinned `acp-rs` Git revision; a lockfile alone does not vendor dependency sources.

## Keeping the shared core synchronized

`acp-py` and `acp-ts` each depend on both `acp-rs` and `acp-rs-bindings` at the same full Git commit from this repository. After merging a core change, deliberately update both pins in each binding's `Cargo.toml`, regenerate its `Cargo.lock`, and run its complete test suite before release. Do not mix core and common-binding revisions.

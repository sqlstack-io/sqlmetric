# Contributing to SQLMetric

## Setup

You need [rustup](https://rustup.rs), which installs the toolchain `rust-toolchain.toml` pins,
and [uv](https://docs.astral.sh/uv/) for the repository checks.

```bash
uv sync
make help
```

## Checks

| Target | What it runs |
| --- | --- |
| `make check` | Formatting, Clippy and the Rust tests, for quick checks while you work. |
| `make test-crate CRATE=sqlmetric` | One crate's tests. |
| `make gate` | The merge gate: Fensu, Clippy, every test, the content guard and the oldest-toolchain build. |

Library and binary code returns errors as values and never panics; Clippy rejects `unwrap`,
`expect` and `panic!` outside tests.

## Pull requests

Branches are named `<type>/<kebab-case>`, such as `feat/time-spine`, and titles follow
[Conventional Commits](https://www.conventionalcommits.org). Run `make gate` on the final head
and say in the description that it passed.

Test fixtures are synthetic: shops, orders, customers and products, with `example.com` for any
address.

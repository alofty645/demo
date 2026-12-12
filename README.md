# PLM Platform POC

[![CI](https://github.com/alofty645/demo/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/alofty645/demo/actions/workflows/ci.yml)

A graph-native, low-code Product Lifecycle Management proof of concept: engineers define
linked tables, manage revisions and see downstream change impact.

See [CLAUDE.md](CLAUDE.md) for architecture, commands and decisions, and
[SECURITY.md](SECURITY.md) for what is hardened today.

Every push and pull request runs the CI workflow: `cargo fmt --check`, `cargo clippy -D warnings`,
the backend integration tests against Postgres 16, `cargo audit`, and on the frontend
`npm run format:check`, `npm run lint`, `npm run build` and `npm audit --audit-level=high`.

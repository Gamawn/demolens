# Vendored: LaihoE/demoparser

- Source: https://github.com/LaihoE/demoparser
- Commit: `0f587c692e781d9aa4244660025c62d70e86d045` (2026-11-29)
- License: MIT (see `LICENSE`)
- Copied: `src/parser` → `parser/`, `src/csgoproto` → `csgoproto/`. `_reference/python_lib.rs` is the
  Python wrapper, kept only as a usage reference (not compiled).

## Local changes

- Removed `parser/build.rs` and `csgoproto/build.rs`: they `git clone` GameTracking-CS2 (3.4 GB) and run
  `protoc`. The generated `csgoproto/src/{protobuf,maps,message_type}.rs` are committed upstream and are used as-is.
- Removed the generator `csgoproto/src/{main,parser}.rs` (and its `winnow` dependency), `parser/src/bin/parse_bench.rs`,
  `parser/src/e2e_test.rs` (+ its `mod` line in `lib.rs`), the test demo and lock files.
- `Cargo.toml`: dropped `[profile.*]` (ignored in a workspace), build-dependencies; compiler warnings silenced.

## Updating after a CS2 patch

Download `src/parser` and `src/csgoproto` from a newer commit, repeat the changes above, rebuild, and run
`demolens-cli analyze` on a few recent demos.

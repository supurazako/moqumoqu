# Fuzz targets

Coverage-guided fuzzing uses [`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz)
and libFuzzer on the nightly toolchain. The targets are outside the main
workspace so normal `cargo test --workspace` stays on stable.

```sh
rustup toolchain install nightly --profile minimal
cargo install --locked cargo-fuzz

cargo +nightly fuzz list
cargo +nightly fuzz run moqt_parse -- -max_total_time=30
cargo +nightly fuzz run policy_parse -- -max_total_time=30
cargo +nightly fuzz run provision_commands -- -max_total_time=30
cargo +nightly fuzz run provision_decode -- -max_total_time=30
```

Targets:

- `moqt_parse`: every draft-22 control/data/fetch/datagram/auth parser,
  asserting bounded consumption and RangeFilter encode/decode round trips.
- `policy_parse`: relay scoped-token policy parser and authorization checks
  (rule-count bound, deterministic parse, token-rule comparison).
- `provision_commands`: serial provisioning state machine, including commit
  invariants and schema v3 re-encoding.
- `provision_decode`: length-prefixed NVS blob decoder, checking decoded
  configs validate and re-encode as schema v3.

Crashes are written under `fuzz/artifacts/<target>/`; replay one with:

```sh
cargo +nightly fuzz run <target> fuzz/artifacts/<target>/<crash-file>
```

`corpus/`, `artifacts/`, `coverage/` and `target/` are ignored local fuzzing
outputs. Deterministic parser, security and provisioning suites remain the
stable regression layer.

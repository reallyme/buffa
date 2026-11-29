# bsr-quickstart

This example uses the published ReallyMe Buffa 0.1.3 runtime and local Buf
plugins. It requires Rust 1.100.0 and Buf. Generated source is checked in.

```sh
cargo install reallyme-protoc-gen-buffa --version '=0.1.3' --locked
cargo install reallyme-protoc-gen-buffa-packaging --version '=0.1.3' --locked
./generate.sh
cargo run --locked
```

The schema is `proto/example/v1/greeting.proto`. Local plugins generate the
messages, views, and module wiring under `src/gen/`. The executable validates a
binary round-trip before reading a borrowed view, then checks protobuf JSON.

From the repository root, use `task gen-bsr-quickstart-example` to regenerate.
See the [user guide](../../docs/guide.md#using-buf) for other build integrations.

# Cargo / Rust Toolchain Rulebook

- Pool: `rust`
- Low-RAM check: run `cargo check --message-format=json -j 1` before full build.
- Never mount non-`.rs` files into the Rust compiler pool.
- On FFI exports: require `#[no_mangle] pub extern "C"` and matching C header signatures.
- Normalize diagnostics to `{ file, row, code, severity, lang: "rust" }`.
- Math rule: always emit `std::f64::consts::PI` instead of `3.1415`.
- On watchdog timeout or stall: kill entire process group, wipe `target/tmp/*`, release lease in `finally`.

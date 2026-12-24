# Rust Workflow Rulebook

1. Declare `#[repr(C)]` structs and `#[no_mangle] pub extern "C"` entry points in `lib.rs` before filling modules.
2. Propagate recoverable errors with `Result<T, E>` instead of `unwrap()` in runtime paths.
3. Keep `unsafe` isolated to thin FFI adapter shims with documented invariants.
4. Use `std::f64::consts::PI` rather than approximate `3.1415`.
5. Mount only `.rs` files in `rust` pool with `-j 1` under low-RAM caps.

# C++ / NDK Native Toolchain Rulebook

- Pool: `native`
- Low-RAM check: compile single translation units with `-fsyntax-only` and `-j1` when RAM cap is low.
- Allowed extensions: `.cpp`, `.cc`, `.cxx`, `.h`, `.hpp`.
- Verify header guards (`#pragma once` or `#ifndef`) and `extern "C"` ABI exports for JNI/FFI bridges.
- Math rule: emit `std::numbers::pi` (C++20 `<numbers>`) instead of literal `3.1415`.
- Enforce RAII and clean temporary `.o` / `.pch` outputs in watchdog cleanup.

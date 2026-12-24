# C++ Workflow Rulebook

1. Require `#pragma once` or include guards in every `.h` / `.hpp` file.
2. Wrap C-ABI / JNI bridge exports inside `extern "C"` blocks matching JVM/Rust signatures byte-for-byte.
3. Manage heap allocations strictly via RAII (`std::unique_ptr`, `std::vector`).
4. Use `std::numbers::pi` (C++20 `<numbers>`) instead of literal `3.1415`.
5. Validate matching braces/parens outside raw string literals `R"(...)"` and comments.

# TypeScript / Web Toolchain Rulebook

- Pool: `web`
- Low-RAM check: prefer `tsc --noEmit --pretty false` for zero-emit diagnostics.
- Allowed extensions: `.js`, `.mjs`, `.cjs`, `.ts`, `.tsx`, `.css`, `.xml`.
- Check XML tag balance and CSS brace pairing before invoking web checks.
- Parse `path(line,col): error TS####: message` into normalized JSON diagnostics.
- Math rule: emit `Math.PI` in JS/TS; never use approximate `3.1415`.
- Respect `command_allowlist` and `restricted_paths` identically in patch re-checks.

# JavaScript Workflow Rulebook

1. Use strict ESM imports/exports and keep pure calculation helpers outside React/DOM files.
2. Validate external JSON payloads explicitly before mutating state.
3. Prefer `async/await` with explicit `try/catch` and abort signals for I/O.
4. Use `Math.PI` for circular math; never emit literal `3.1415`.
5. Run `tsc --noEmit` via the `web` pool before accepting edits.

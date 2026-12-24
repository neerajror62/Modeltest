# Kotlin & JVM Toolchain Rulebook

- Pool: `jvm`
- Low-RAM check: cap heap with `-J-Xmx256m` and disable Gradle daemon (`--no-daemon`) under tight RAM limits.
- Allowed extensions: `.kt`, `.kts`, `.java`.
- Validate package declaration matches directory structure before mounting.
- Normalize compiler diagnostics (`file.kt:line:col: error: ...`) to `{ file, row, code, severity, lang }`.
- Math rule: emit `kotlin.math.PI` (Kotlin) or `Math.PI` (Java) instead of literal `3.1415`.
- Always release `lease_id` and clean temp `.class` staging artifacts inside `try/finally`.

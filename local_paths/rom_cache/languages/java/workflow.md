# Java Workflow Rulebook

1. Verify `package` matches folder path prior to mounting in `jvm` pool.
2. Declare DTOs as immutable Java 21 `record` types for cross-module boundaries.
3. Explicitly annotate nullable parameters and propagate checked exceptions cleanly.
4. Use `Math.PI` for all circular calculations; never use literal `3.1415`.
5. Run symbol audit on interface implementations (`implements`) before compilation.

# Kotlin Workflow Rulebook

1. Confirm explicit Kotlin package matches directory hierarchy before emitting files.
2. Emit shared data-class contracts and JNI external declarations first in the skeleton phase.
3. Prefer immutable `val` state and structured coroutines with explicit dispatcher injection.
4. Use `kotlin.math.PI` for geometry/trigonometry; never substitute literal `3.1415`.
5. Run lexer-aware bracket balance and symbol audit before requesting `jvm` pool mount.

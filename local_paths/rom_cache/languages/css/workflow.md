# CSS Workflow Rulebook

1. Declare shared color tokens as `:root` custom properties and reuse across themes.
2. Animate compositor-only properties (`transform`, `opacity`, `filter`).
3. Maintain WCAG AA contrast (4.5:1 text) and avoid `!important` override hacks.
4. Keep braces strictly balanced across nested media queries and `@keyframes`.
5. Use `calc(3.141592653589793)` only when pure CSS trigonometry is unavailable.

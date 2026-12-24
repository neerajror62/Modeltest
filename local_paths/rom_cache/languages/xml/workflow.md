# XML Workflow Rulebook

1. Enforce single root element and explicit namespace declarations (`xmlns:android`).
2. Escape attribute values (`&amp;`, `&lt;`, `&quot;`) inside resource strings.
3. Verify balanced open/close tags via lexer-aware checker skipping comments and CDATA.
4. Keep shared color tokens synchronized with Kotlin/CSS contract definitions.
5. Never embed executable scripts or restricted local disk paths in XML manifests.

//! Incremental grammar for rendered tokens (the decoder inserts spaces between pieces).
use crate::chunk_gate::{BATCH_CLOSE, BATCH_OPEN};
use crate::lang_rulebook::LanguageRulebook;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrammarError {
    Delimiter,
    Literal,
    Fence,
    Header,
    Language,
    Depth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialect {
    Generic,
    Rust,
    Kotlin,
    Java,
    Web,
    Cpp,
    Json,
    Diff,
    Text,
}

impl Dialect {
    fn named(language: &str) -> Option<Self> {
        let name = language.trim();
        let choices = [
            (Self::Rust, &["rust", "rs", "cargo"][..]),
            (Self::Kotlin, &["kotlin", "kt", "kts"][..]),
            (Self::Java, &["java"][..]),
            (
                Self::Web,
                &[
                    "typescript",
                    "ts",
                    "tsx",
                    "tsc",
                    "javascript",
                    "js",
                    "jsx",
                    "css",
                ][..],
            ),
            (Self::Cpp, &["cpp", "c++", "cc", "c", "h", "hpp"][..]),
            (Self::Json, &["json", "jsonc"][..]),
            (Self::Diff, &["diff", "patch"][..]),
            (
                Self::Text,
                &["text", "plain-text", "txt", "xml", "html"][..],
            ),
        ];
        choices
            .into_iter()
            .find(|(_, aliases)| aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
            .map(|(dialect, _)| dialect)
    }

    fn nested_comments(self) -> bool {
        matches!(self, Self::Rust | Self::Kotlin)
    }
}

#[derive(Clone, Copy, Default)]
pub struct GrammarPolicy {
    active: Option<Dialect>,
    forbid_approx_pi: bool,
}

impl GrammarPolicy {
    pub fn from_rulebook(rulebook: &LanguageRulebook) -> Self {
        Self {
            active: Dialect::named(&rulebook.language).filter(|lang| *lang != Dialect::Text),
            forbid_approx_pi: rulebook.sections.iter().any(|section| {
                matches!(section.kind, "toolchain" | "workflow")
                    && section.text.contains("`3.1415`")
                    && (section.text.contains("::PI")
                        || section.text.contains(".PI")
                        || section.text.contains("::pi"))
            }),
        }
    }

    fn fence(self, name: &str) -> Result<Dialect, GrammarError> {
        if name.is_empty() {
            return Ok(self.active.unwrap_or(Dialect::Generic));
        }
        let dialect = match Dialect::named(name) {
            Some(dialect) => dialect,
            None if self.active.is_none()
                && name.len() <= 32
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-+".contains(&b)) =>
            {
                Dialect::Text
            }
            None => return Err(GrammarError::Language),
        };
        let allowed = self.active.is_none_or(|active| {
            dialect == active
                || matches!(
                    (active, dialect),
                    (Dialect::Java, Dialect::Kotlin) | (Dialect::Kotlin, Dialect::Java)
                )
                || matches!(dialect, Dialect::Json | Dialect::Diff | Dialect::Text)
        });
        allowed.then_some(dialect).ok_or(GrammarError::Language)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Region {
    Prose,
    Fence(Dialect),
    Batch,
    ClosedBatch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PatchHeader {
    Idle,
    OldPath,
    NewMarker,
    NewPath,
    HunkMarker,
    HunkOld,
    HunkNew,
    HunkClose,
}

#[derive(Clone, Copy)]
pub struct GrammarGuard {
    policy: GrammarPolicy,
    region: Region,
    stack: [u8; 256],
    depth: usize,
    quote: u8,
    escaped: bool,
    comment_depth: u8,
    line_comment: bool,
    raw_hashes: Option<u8>,
    triple_quote: bool,
    cpp_raw: Option<([u8; 16], usize)>,
    has_text: bool,
    batch_root_seen: bool,
    header: PatchHeader,
    patch_has_hunk: bool,
}

impl GrammarGuard {
    pub fn new(policy: GrammarPolicy) -> Self {
        Self {
            policy,
            region: Region::Prose,
            stack: [0; 256],
            depth: 0,
            quote: 0,
            escaped: false,
            comment_depth: 0,
            line_comment: false,
            raw_hashes: None,
            triple_quote: false,
            cpp_raw: None,
            has_text: false,
            batch_root_seen: false,
            header: PatchHeader::Idle,
            patch_has_hunk: false,
        }
    }

    fn literal_open(self) -> bool {
        self.quote != 0 || self.raw_hashes.is_some() || self.triple_quote || self.cpp_raw.is_some()
    }
    fn neutral(self) -> bool {
        !self.literal_open() && self.comment_depth == 0 && !self.line_comment
    }
    fn balanced(self) -> bool {
        !self.literal_open()
            && self.depth == 0
            && self.comment_depth == 0
            && self.header == PatchHeader::Idle
    }

    pub fn can_finish(self) -> bool {
        matches!(self.region, Region::Prose | Region::ClosedBatch) && self.balanced()
    }

    /// The source guard is unchanged when this lookahead rejects a candidate.
    pub fn permits(self, piece: &str, terminal: bool) -> bool {
        if !terminal && self.region == Region::Prose && !piece.starts_with(['<', '`']) {
            return true;
        }
        let mut trial = self;
        trial.advance(piece).is_ok() && (!terminal || trial.can_finish())
    }

    pub fn advance(&mut self, piece: &str) -> Result<(), GrammarError> {
        if piece.is_empty() {
            return Ok(());
        }
        if self.region == Region::Prose && !self.has_text && piece == BATCH_OPEN {
            self.region = Region::Batch;
            self.has_text = true;
            return Ok(());
        }
        if self.region == Region::Batch && self.neutral() && piece == BATCH_CLOSE {
            if !self.batch_root_seen || !self.balanced() {
                return Err(GrammarError::Delimiter);
            }
            self.region = Region::ClosedBatch;
            return Ok(());
        }
        if piece.trim().is_empty() && self.region == Region::ClosedBatch {
            return Ok(());
        }
        if self.neutral() {
            if piece.starts_with("<batch_edit")
                || piece.starts_with("</batch_edit")
                || self.region == Region::ClosedBatch
            {
                return Err(GrammarError::Header);
            }
            if let Some(info) = piece.strip_prefix("```") {
                match self.region {
                    Region::Prose => {
                        self.region = Region::Fence(self.policy.fence(info)?);
                        self.has_text = true;
                        self.patch_has_hunk = false;
                        return Ok(());
                    }
                    Region::Fence(dialect) => {
                        if !info.is_empty()
                            || !self.balanced()
                            || (dialect == Dialect::Diff && !self.patch_has_hunk)
                        {
                            return Err(GrammarError::Fence);
                        }
                        self.region = Region::Prose;
                        return Ok(());
                    }
                    _ => return Err(GrammarError::Fence),
                }
            }
        }
        let dialect = match self.region {
            Region::Prose => {
                self.has_text = true;
                return Ok(());
            }
            Region::Fence(Dialect::Diff) => return self.advance_patch(piece),
            Region::Fence(Dialect::Text) => return Ok(()),
            Region::Fence(lang) => lang,
            Region::Batch => Dialect::Json,
            Region::ClosedBatch => return Err(GrammarError::Header),
        };
        // A backslash escaped the separator inserted between tokens.
        self.escaped = false;
        let bytes = piece.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            let tail = &bytes[i..];
            if self.line_comment {
                if b == b'\n' {
                    self.line_comment = false;
                }
            } else if self.comment_depth != 0 {
                if tail.starts_with(b"*/") {
                    self.comment_depth -= 1;
                    i += 2;
                    continue;
                }
                if dialect.nested_comments() && tail.starts_with(b"/*") {
                    self.comment_depth = self
                        .comment_depth
                        .checked_add(1)
                        .ok_or(GrammarError::Depth)?;
                    i += 2;
                    continue;
                }
            } else if let Some(count) = self.raw_hashes {
                let count = usize::from(count);
                if b == b'"'
                    && tail
                        .get(1..1 + count)
                        .is_some_and(|hashes| hashes.iter().all(|h| *h == b'#'))
                {
                    self.raw_hashes = None;
                    i += count + 1;
                    continue;
                }
            } else if let Some((delimiter, len)) = self.cpp_raw {
                if b == b')'
                    && tail.get(1..len + 1) == Some(&delimiter[..len])
                    && tail.get(len + 1) == Some(&b'"')
                {
                    self.cpp_raw = None;
                    i += len + 2;
                    continue;
                }
            } else if self.triple_quote {
                if tail.starts_with(b"\"\"\"") {
                    self.triple_quote = false;
                    i += 3;
                    continue;
                }
            } else if self.quote != 0 {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == self.quote {
                    self.quote = 0;
                } else if b < b' ' && dialect == Dialect::Json {
                    return Err(GrammarError::Literal);
                }
            } else {
                if self.region == Region::Batch && self.depth == 0 && !b.is_ascii_whitespace() {
                    if self.batch_root_seen || b != b'{' {
                        return Err(GrammarError::Delimiter);
                    }
                    self.batch_root_seen = true;
                }
                if dialect != Dialect::Json {
                    if tail.starts_with(b"//") {
                        self.line_comment = true;
                        i += 2;
                        continue;
                    }
                    if tail.starts_with(b"/*") {
                        self.comment_depth = 1;
                        i += 2;
                        continue;
                    }
                    if matches!(dialect, Dialect::Kotlin | Dialect::Java)
                        && tail.starts_with(b"\"\"\"")
                    {
                        self.triple_quote = true;
                        i += 3;
                        continue;
                    }
                    if dialect == Dialect::Rust && b == b'r' {
                        let count = tail[1..].iter().take_while(|&&x| x == b'#').count();
                        if tail.get(count + 1) == Some(&b'"') {
                            self.raw_hashes =
                                Some(u8::try_from(count).map_err(|_| GrammarError::Depth)?);
                            i += count + 2;
                            continue;
                        }
                    }
                }
                if dialect == Dialect::Cpp && tail.starts_with(b"R\"") {
                    let delimiter = tail[2..].iter().take_while(|&&c| c != b'(').count();
                    if delimiter <= 16
                        && tail.get(delimiter + 2) == Some(&b'(')
                        && tail[2..2 + delimiter]
                            .iter()
                            .all(|c| c.is_ascii_graphic() && !b"()\\".contains(c))
                    {
                        let mut marker = [0; 16];
                        marker[..delimiter].copy_from_slice(&tail[2..2 + delimiter]);
                        self.cpp_raw = Some((marker, delimiter));
                        i += delimiter + 3;
                        continue;
                    }
                    return Err(GrammarError::Literal);
                }
                if self.policy.forbid_approx_pi
                    && !matches!(dialect, Dialect::Json | Dialect::Text)
                    && tail.starts_with(b"3.1415")
                    && i.checked_sub(1)
                        .and_then(|before| bytes.get(before))
                        .is_none_or(|b| !b.is_ascii_alphanumeric() && !b"._".contains(b))
                    && tail
                        .get(6)
                        .is_none_or(|b| !b.is_ascii_digit() && *b != b'.')
                {
                    return Err(GrammarError::Language);
                }
                match b {
                    b'"' => self.quote = b,
                    b'`' if dialect == Dialect::Web => self.quote = b,
                    b'\'' if dialect != Dialect::Json => {
                        // Rust lifetime names (e.g. 'a and 'static) are not literals.
                        let lifetime = dialect == Dialect::Rust
                            && tail
                                .get(1)
                                .is_some_and(|x| x.is_ascii_alphabetic() || *x == b'_')
                            && tail.get(
                                1 + tail[1..]
                                    .iter()
                                    .take_while(|x| x.is_ascii_alphanumeric() || **x == b'_')
                                    .count(),
                            ) != Some(&b'\'');
                        if !lifetime {
                            self.quote = b;
                        }
                    }
                    b'(' | b'{' | b'[' if b != b'(' || dialect != Dialect::Json => {
                        *self.stack.get_mut(self.depth).ok_or(GrammarError::Depth)? = match b {
                            b'(' => b')',
                            b'{' => b'}',
                            _ => b']',
                        };
                        self.depth += 1;
                    }
                    b')' | b'}' | b']' => {
                        let idx = self.depth.checked_sub(1).ok_or(GrammarError::Delimiter)?;
                        if self.stack[idx] != b {
                            return Err(GrammarError::Delimiter);
                        }
                        self.depth = idx;
                    }
                    b'(' | b'\'' | b'`' if dialect == Dialect::Json => {
                        return Err(GrammarError::Literal)
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        Ok(())
    }

    fn advance_patch(&mut self, piece: &str) -> Result<(), GrammarError> {
        if piece.trim().is_empty() {
            return Ok(());
        }
        // A decoded piece may be an entire header line or one whitespace token.
        let mut words = piece.split_whitespace();
        while let Some(word) = words.next() {
            self.header = match self.header {
                PatchHeader::Idle if word == "---" => PatchHeader::OldPath,
                PatchHeader::Idle if self.patch_has_hunk && word == "@@" => PatchHeader::HunkOld,
                PatchHeader::Idle if word == "+++" || word.starts_with("@@") => {
                    return Err(GrammarError::Header)
                }
                PatchHeader::Idle => break, // Diff payload is not a new header.
                PatchHeader::OldPath if diff_path(word) => PatchHeader::NewMarker,
                PatchHeader::NewMarker if word == "+++" => PatchHeader::NewPath,
                PatchHeader::NewPath if diff_path(word) => PatchHeader::HunkMarker,
                PatchHeader::HunkMarker if word == "@@" => PatchHeader::HunkOld,
                PatchHeader::HunkOld if diff_range(word, '-') => PatchHeader::HunkNew,
                PatchHeader::HunkNew if diff_range(word, '+') => PatchHeader::HunkClose,
                PatchHeader::HunkClose if word == "@@" => {
                    self.patch_has_hunk = true;
                    PatchHeader::Idle
                }
                _ => return Err(GrammarError::Header),
            };
        }
        Ok(())
    }
}

fn diff_path(word: &str) -> bool {
    word == "/dev/null"
        || crate::edit_plan::is_project_relative(
            word.strip_prefix("a/")
                .or_else(|| word.strip_prefix("b/"))
                .unwrap_or(word),
        )
}

fn diff_range(word: &str, sign: char) -> bool {
    let Some(range) = word.strip_prefix(sign) else {
        return false;
    };
    let mut fields = range.split(',');
    let valid = |s: &str| {
        !s.is_empty() && s.bytes().all(|n| n.is_ascii_digit()) && s.parse::<u32>().is_ok()
    };
    fields.next().is_some_and(valid) && fields.next().is_none_or(valid) && fields.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enforces_dialect_and_closes_literals_across_pieces() {
        let mut rust = GrammarGuard::new(GrammarPolicy {
            active: Some(Dialect::Rust),
            ..Default::default()
        });
        assert!(!rust.permits("```kotlin", false));
        rust.advance("```rust").unwrap();
        rust.advance("fn example<'a>() {").unwrap();
        rust.advance("let x = r#\"[}").unwrap();
        assert!(!rust.can_finish());
        rust.advance("\"#; /* nested /* } */ */ }").unwrap();
        rust.advance("```").unwrap();
        assert!(rust.can_finish());
    }

    #[test]
    fn patch_header_cannot_finish_without_target_and_range() {
        let mut patch = GrammarGuard::new(GrammarPolicy::default());
        patch.advance("```diff").unwrap();
        patch.advance("--- a/src/main.rs").unwrap();
        assert!(!patch.permits("+++ ../../main.rs", false));
        patch.advance("+++ b/src/main.rs").unwrap();
        patch.advance("@@ -1,2 +1,3 @@").unwrap();
        patch.advance("```").unwrap();
        assert!(patch.can_finish());
    }

    #[test]
    fn reads_rulebook_numeric_constraint_and_ignores_cpp_raw_contents() {
        use crate::lang_rulebook::RuleSection;
        let rules = LanguageRulebook {
            language: "cpp".into(),
            sections: vec![RuleSection {
                kind: "toolchain",
                text: "Use std::numbers::pi instead of `3.1415`.".into(),
            }],
        };
        let mut guard = GrammarGuard::new(GrammarPolicy::from_rulebook(&rules));
        guard.advance("```cpp").unwrap();
        assert!(!guard.permits("auto angle = 3.1415;", false));
        guard.advance("auto angle = std::numbers::pi;").unwrap();
        guard.advance(r#"auto label = R"test([3.1415"#).unwrap();
        guard.advance(r#"}])test";"#).unwrap();
        guard.advance("```").unwrap();
        assert!(guard.can_finish());
    }
}

//! Phase 28 — Hindi (Devanagari), Hinglish, and English locale detector,
//! intent phrase normalizer, and clean reply formatter.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplyLocale {
    HindiDevanagari,
    Hinglish,
    English,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationalKind {
    Greeting,
    Thanks,
    Wellbeing,
    Help,
    FolderOverview,
    ActiveFileSummary,
    General,
}

const HINGLISH_MARKERS: &[&str] = &[
    "namaste",
    "namaskar",
    "kaise",
    "kya",
    "karo",
    "karein",
    "karen",
    "karna",
    "banao",
    "banaye",
    "batao",
    "dikhao",
    "padho",
    "likho",
    "badlo",
    "sudharo",
    "chahiye",
    "hai",
    "hain",
    "mein",
    "me",
    "andar",
    "naya",
    "nayi",
    "nai",
    "pehle",
    "yojana",
    "kholo",
    "dhundo",
    "dhundho",
    "khojo",
    "shukriya",
    "dhanyavaad",
    "dhanyawad",
    "samjhao",
    "madad",
    "kaam",
    "sabhi",
    "saare",
];

fn contains_devanagari(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{0900}'..='\u{097F}').contains(&c))
}

fn contains_word(lower: &str, target: &str) -> bool {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|w| w == target)
}

/// Detects whether the user wrote in Devanagari Hindi, Romanized Hinglish, or English.
pub fn detect_locale(prompt: &str) -> ReplyLocale {
    if contains_devanagari(prompt) {
        return ReplyLocale::HindiDevanagari;
    }
    let lower = prompt.to_ascii_lowercase();
    let hits = HINGLISH_MARKERS
        .iter()
        .filter(|marker| contains_word(&lower, marker))
        .count();
    if hits >= 1 {
        ReplyLocale::Hinglish
    } else {
        ReplyLocale::English
    }
}

/// Normalizes Hindi/Hinglish action verbs & connectors while keeping paths, quotes, and slash commands intact.
pub fn normalize_for_intent_routing(prompt: &str) -> String {
    let trimmed = prompt.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return trimmed.to_owned();
    }

    let locale = detect_locale(trimmed);
    if locale == ReplyLocale::English {
        return trimmed.to_owned();
    }

    let mut out = trimmed.to_owned();

    // Pre-phrase Devanagari & Hinglish substitutions (preserve ASCII paths & symbols untouched).
    let phrase_map: &[(&str, &str)] = &[
        ("के अंदर", " inside "),
        ("में नया", " create new "),
        ("नई फ़ाइल बनाओ", " create new file "),
        ("नई फाइल बनाओ", " create new file "),
        ("नया फ़ाइल बनाओ", " create new file "),
        ("नया फाइल बनाओ", " create new file "),
        ("फ़ाइल बनाओ", " create file "),
        ("फाइल बनाओ", " create file "),
        ("बनाओ", " create "),
        ("बनाएं", " create "),
        ("बनाइए", " create "),
        ("पढ़ो", " read "),
        ("खोलो", " read "),
        ("दिखाओ", " show "),
        ("बदलो", " edit "),
        ("अपडेट करो", " update "),
        ("सुधारो", " fix "),
        ("ढूंढो", " search "),
        ("खोजो", " search "),
        ("बिल्ड चेक करो", " verify build "),
        ("चेक करो", " verify build "),
        ("योजना बनाओ", " plan first "),
        ("पहले प्लान", " plan first "),
        ("समझाओ", " explain "),
        ("फ़ाइल", " file "),
        ("फाइल", " file "),
        ("ke andar", " inside "),
        ("ke baare mein", " explain "),
        ("build check karo", " verify build "),
        ("compile check karo", " verify build "),
        ("check karo", " verify build "),
        ("verify karo", " verify build "),
        ("naya txt file", " new txt file "),
        ("nayi txt file", " new txt file "),
        ("naya file", " new file "),
        ("nayi file", " new file "),
        ("nai file", " new file "),
        ("file banao", " create file "),
        ("banao", " create "),
        ("banaye", " create "),
        ("padho", " read "),
        ("kholo", " read "),
        ("dikhao", " show "),
        ("badlo", " edit "),
        ("sudharo", " fix "),
        ("update karo", " update "),
        ("edit karo", " edit "),
        ("change karo", " edit "),
        ("dhundo", " search "),
        ("dhundho", " search "),
        ("khojo", " search "),
        ("search karo", " search "),
        ("samjhao", " explain "),
        ("yojana", " plan "),
    ];

    for (src, dst) in phrase_map {
        if out.contains(src) {
            out = out.replace(src, dst);
        } else {
            let lower_out = out.to_ascii_lowercase();
            let lower_src = src.to_ascii_lowercase();
            if lower_src.is_ascii() && lower_out.contains(&lower_src) {
                let mut rebuilt = String::with_capacity(out.len() + 8);
                let mut cursor = 0usize;
                while let Some(pos) = lower_out[cursor..].find(&lower_src) {
                    let abs = cursor + pos;
                    let before_ok = abs == 0
                        || !out.as_bytes()[abs - 1].is_ascii_alphanumeric();
                    let after_idx = abs + lower_src.len();
                    let after_ok = after_idx >= out.len()
                        || !out.as_bytes()[after_idx].is_ascii_alphanumeric();
                    rebuilt.push_str(&out[cursor..abs]);
                    if before_ok && after_ok {
                        rebuilt.push_str(dst);
                    } else {
                        rebuilt.push_str(&out[abs..after_idx]);
                    }
                    cursor = after_idx;
                }
                rebuilt.push_str(&out[cursor..]);
                out = rebuilt;
            }
        }
    }

    // Strip pure filler suffixes that break search/target extraction without harming paths.
    let filler_words = ["karo", "kijiye", "please", "zara", "jara"];
    let cleaned_tokens: Vec<&str> = out
        .split_whitespace()
        .filter(|tok| {
            let l = tok.to_ascii_lowercase();
            !filler_words.contains(&l.as_str())
        })
        .collect();
    cleaned_tokens.join(" ")
}

/// Formats conversational replies in Hindi, Hinglish, or English cleanly.
pub fn format_conversational_reply(
    locale: ReplyLocale,
    kind: ConversationalKind,
    active_file: Option<&str>,
    role_label: Option<&str>,
    detail: Option<&str>,
) -> String {
    let file_short = active_file
        .and_then(|p| p.replace('\\', "/").rsplit('/').next().map(str::to_owned))
        .filter(|s| !s.is_empty());

    match (locale, kind) {
        (ReplyLocale::HindiDevanagari, ConversationalKind::Greeting) => match (file_short, role_label) {
            (Some(name), Some(role)) => format!(
                "नमस्ते! अभी {name} ({role}) खुला है। बताइए क्या देखना, बदलना या बनाना है?"
            ),
            (Some(name), None) => format!("नमस्ते! अभी {name} खुला है। बताइए क्या मदद करूँ?"),
            _ => "नमस्ते! बताइए आज किस फ़ाइल या काम में मदद करूँ?".to_owned(),
        },
        (ReplyLocale::Hinglish, ConversationalKind::Greeting) => match (file_short, role_label) {
            (Some(name), Some(role)) => format!(
                "Namaste! Abhi {name} ({role}) khula hai. Batayein kya inspect, edit, ya create karna hai?"
            ),
            (Some(name), None) => format!("Namaste! Abhi {name} khula hai. Batayein kya karna hai?"),
            _ => "Namaste! Batayein kis file ya kaam mein madad karun?".to_owned(),
        },
        (ReplyLocale::English, ConversationalKind::Greeting) => match (file_short, role_label) {
            (Some(name), Some(role)) => format!(
                "Hi! I have {name} ({role}) open if you want to inspect or update it, or tell me what else you'd like to do."
            ),
            (Some(name), None) => format!("Hi! I have {name} open. Tell me what you'd like to do."),
            _ => "Hi! What would you like to work on?".to_owned(),
        },

        (ReplyLocale::HindiDevanagari, ConversationalKind::Thanks) => {
            "स्वागत है! बताइए अगला काम क्या करना है।".to_owned()
        }
        (ReplyLocale::Hinglish, ConversationalKind::Thanks) => {
            "Shukriya! Batayein aage kya karna hai.".to_owned()
        }
        (ReplyLocale::English, ConversationalKind::Thanks) => {
            "You're welcome! Let me know what you'd like to do next.".to_owned()
        }

        (ReplyLocale::HindiDevanagari, ConversationalKind::Wellbeing) => {
            "मैं बिल्कुल ठीक हूँ और मदद के लिए तैयार हूँ। बताइए कौन-सी फ़ाइल देखनी या बनानी है?".to_owned()
        }
        (ReplyLocale::Hinglish, ConversationalKind::Wellbeing) => {
            "Main bilkul theek hoon aur madad ke liye ready hoon. Batayein kaun-si file dekhni, banani, ya edit karni hai?".to_owned()
        }
        (ReplyLocale::English, ConversationalKind::Wellbeing) => {
            "Doing well and ready to help. Tell me what file to inspect, create, or edit.".to_owned()
        }

        (ReplyLocale::HindiDevanagari, ConversationalKind::Help) => {
            "मैं फ़ाइल पढ़ और समझा सकता हूँ, नई फ़ाइल बना सकता हूँ (जैसे \"नई txt फ़ाइल बनाओ\"), बदलाव कर सकता हूँ, कोड खोज सकता हूँ और बिल्ड जाँच सकता हूँ।".to_owned()
        }
        (ReplyLocale::Hinglish, ConversationalKind::Help) => {
            "Main files padh aur samjha sakta hoon, nayi file bana sakta hoon (jaise \"naya txt file banao\"), edits stage kar sakta hoon, code search kar sakta hoon, aur build check kar sakta hoon.".to_owned()
        }
        (ReplyLocale::English, ConversationalKind::Help) => {
            "I can read or explain files, create new files (such as \"create notes.txt\"), apply single-file edits or multi-file batch reviews, search workspace symbols, and run build checks.".to_owned()
        }

        (locale, ConversationalKind::FolderOverview) => {
            let summary = detail.unwrap_or("No project files scanned yet.");
            match locale {
                ReplyLocale::HindiDevanagari => format!("फ़ोल्डर सारांश: {summary}"),
                ReplyLocale::Hinglish => format!("Folder overview: {summary}"),
                ReplyLocale::English => format!("Project overview: {summary}"),
            }
        }

        (locale, ConversationalKind::ActiveFileSummary) => {
            let info = detail.unwrap_or("");
            match (locale, file_short, role_label) {
                (ReplyLocale::HindiDevanagari, Some(name), Some(role)) => {
                    format!("{name} एक {role} फ़ाइल है। {info}").trim().to_owned()
                }
                (ReplyLocale::Hinglish, Some(name), Some(role)) => {
                    format!("{name} ek {role} file hai. {info}").trim().to_owned()
                }
                (_, Some(name), Some(role)) => {
                    format!("{name} is a {role} file. {info}").trim().to_owned()
                }
                _ => info.to_owned(),
            }
        }

        (ReplyLocale::HindiDevanagari, ConversationalKind::General) => match (file_short, role_label) {
            (Some(name), Some(role)) => format!(
                "अभी {name} ({role}) खुला है। इसे समझाने, बदलने, नई फ़ाइल बनाने, या बिल्ड जाँचने के लिए लिखें।"
            ),
            _ => "किसी फ़ाइल को पढ़ने, नई फ़ाइल बनाने (जैसे \"नई txt फ़ाइल बनाओ\"), कोड खोजने, या बिल्ड जाँचने के लिए लिखें।".to_owned(),
        },
        (ReplyLocale::Hinglish, ConversationalKind::General) => match (file_short, role_label) {
            (Some(name), Some(role)) => format!(
                "Abhi {name} ({role}) khula hai. Isse explain ya edit karne, nayi file banane, ya build check karne ko bolein."
            ),
            _ => "Kisi file ko padhne, edit karne, nayi file banane (jaise \"naya txt file banao\"), search karne, ya build check karne ke liye likhein.".to_owned(),
        },
        (ReplyLocale::English, ConversationalKind::General) => match (file_short, role_label) {
            (Some(name), Some(role)) => format!(
                "I'm looking at {name} ({role}). Ask me to explain or edit it, create a new file, or check the build."
            ),
            _ => "Ask me to inspect or edit a file, create a new file (for example \"create notes.txt\"), search for a symbol, or check the build.".to_owned(),
        },
    }
}

/// Localizes concise action completion replies into Hindi/Hinglish while preserving English details.
pub fn localize_action_reply(
    locale: ReplyLocale,
    english_reply: &str,
    intent_kind: &str,
    target: Option<&str>,
    lines_changed: Option<usize>,
) -> String {
    match locale {
        ReplyLocale::English => english_reply.to_owned(),
        ReplyLocale::HindiDevanagari => match (intent_kind, target) {
            ("create_file", Some(path)) => {
                let n = lines_changed.unwrap_or(1);
                format!("{path} बना दी गई है (+{n} पंक्तियाँ)। बदलाव देखने के लिए Diff खोलें।")
            }
            ("edit_single_file", Some(path)) => {
                format!("{path} अपडेट हो गई है। बदलाव जाँचने के लिए Diff देखें।")
            }
            ("edit_batch", _) => {
                "मल्टी-फ़ाइल बैच समीक्षा के लिए तैयार है। लागू करने से पहले बदलाव देखें।".to_owned()
            }
            _ => english_reply.to_owned(),
        },
        ReplyLocale::Hinglish => match (intent_kind, target) {
            ("create_file", Some(path)) => {
                let n = lines_changed.unwrap_or(1);
                format!("{path} create ho gayi hai (+{n} lines). Diff dekh kar review kar sakte hain.")
            }
            ("edit_single_file", Some(path)) => {
                format!("{path} update ho gayi hai. Review karne ke liye View Changes dekhein.")
            }
            ("edit_batch", _) => {
                "Multi-file batch review ke liye stage ho gaya hai. Apply karne se pehle changes dekhein.".to_owned()
            }
            _ => english_reply.to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_hindi_hinglish_and_english_reliably() {
        assert_eq!(
            detect_locale("नमस्ते, नई txt फ़ाइल बनाओ"),
            ReplyLocale::HindiDevanagari
        );
        assert_eq!(
            detect_locale("naya txt file folder ke andar banao"),
            ReplyLocale::Hinglish
        );
        assert_eq!(
            detect_locale("create new txt file inside folder"),
            ReplyLocale::English
        );
    }

    #[test]
    fn normalizes_hinglish_and_hindi_commands_preserving_paths() {
        let hinglish_create = normalize_for_intent_routing("naya txt file banao");
        assert!(hinglish_create.to_ascii_lowercase().contains("new txt file"));
        assert!(hinglish_create.to_ascii_lowercase().contains("create"));

        let read_main = normalize_for_intent_routing("src/main.rs padho");
        assert!(read_main.contains("src/main.rs"));
        assert!(read_main.to_ascii_lowercase().contains("read"));

        let devanagari = normalize_for_intent_routing("नई txt फ़ाइल बनाओ");
        assert!(devanagari.to_ascii_lowercase().contains("create"));
        assert!(devanagari.to_ascii_lowercase().contains("txt"));

        let build = normalize_for_intent_routing("build check karo");
        assert!(build.to_ascii_lowercase().contains("verify build"));
    }

    #[test]
    fn formats_localized_conversational_and_action_replies() {
        let hi = format_conversational_reply(
            ReplyLocale::HindiDevanagari,
            ConversationalKind::Greeting,
            None,
            None,
            None,
        );
        assert!(hi.contains("नमस्ते"));

        let hg = localize_action_reply(
            ReplyLocale::Hinglish,
            "Created notes.txt.",
            "create_file",
            Some("notes.txt"),
            Some(1),
        );
        assert!(hg.contains("notes.txt"));
        assert!(hg.contains("create ho gayi"));
    }
}

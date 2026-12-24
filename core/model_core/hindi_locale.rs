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
    Identity,
    ProjectKnowledge,
    Acknowledgment,
    Thanks,
    Wellbeing,
    Help,
    CodingGuidance,
    FolderOverview,
    ActiveFileSummary,
    General,
}

const HINGLISH_MARKERS: &[&str] = &[
    "namaste",
    "namaskar",
    "kaise",
    "kya",
    "haal",
    "tum",
    "aap",
    "kaun",
    "kon",
    "sakte",
    "sakta",
    "sakti",
    "hoon",
    "hu",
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
    "baare",
    "pata",
    "haan",
    "han",
    "theek",
    "thik",
    "gaya",
    "gayi",
    "gaye",
    "samajh",
    "samjha",
    "accha",
    "achha",
    "acha",
    "kuch",
    "nahi",
    "nhi",
    "ji",
    "bhi",
    "aage",
    "abhi",
    "chalo",
    "badhiya",
    "badiya",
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
    "samjho",
    "ka",
    "madad",
    "kaam",
    "sabhi",
    "saare",
    "dekho",
    "jaanch",
    "jaancho",
    "karte",
    "karti",
    "karta",
    "hota",
    "hoti",
    "yeh",
    "ye",
    "kis",
    "sudhar",
    "sudharein",
    "dhoondo",
    "dhoondho",
    "nikalo",
    "sakoon",
    "sakun",
    "jodein",
    "jodo",
    "behtar",
    "sujhav",
    "vistaar",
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
        ("वर्कफ़्लो समझो", " learn workflow "),
        ("वर्कफ्लो समझो", " learn workflow "),
        ("प्रोजेक्ट का वर्कफ़्लो", " learn workflow "),
        ("प्रोजेक्ट का वर्कफ्लो", " learn workflow "),
        ("प्रोजेक्ट स्ट्रक्चर", " project structure "),
        ("इस प्रोजेक्ट में क्या करते हैं", " learn workflow "),
        ("इस प्रोजेक्ट के बारे में क्या पता है", " learn workflow "),
        ("इस प्रोजेक्ट के बारे में", " learn workflow "),
        ("यह प्रोजेक्ट क्या करता है", " learn workflow "),
        ("प्रोजेक्ट का काम क्या है", " learn workflow "),
        ("प्रोजेक्ट समझो", " learn workflow "),
        ("यह क्या है", " learn workflow "),
        ("कंपाइल करो", " compile "),
        ("त्रुटियाँ ढूंढो", " find errors "),
        ("एरर ढूंढो", " find errors "),
        ("बग निकालो", " find bugs "),
        ("एरर बताओ", " build errors "),
        ("एरर्स बताओ", " build errors "),
        ("प्रोजेक्ट सुधार", " improve project "),
        ("कैसे सुधारें", " improve project "),
        ("नए फीचर", " next features "),
        ("आइडिया दो", " brainstorm ideas "),
        ("विस्तार से समझाओ", " deep explain "),
        ("आर्किटेक्चर", " architecture "),
        ("प्रोजेक्ट देखो", " verify build "),
        ("फ़ोल्डर देखो", " verify build "),
        ("प्रोजेक्ट जाँच", " verify build "),
        ("चेक करो", " verify build "),
        ("जाँचो", " verify build "),
        ("योजना बनाओ", " plan first "),
        ("पहले प्लान", " plan first "),
        ("समझाओ", " explain "),
        ("समझो", " understand "),
        ("फ़ाइल", " file "),
        ("फाइल", " file "),
        ("ke andar", " inside "),
        ("is project ke baare mein kya pata hai", " learn workflow "),
        ("iss project ke baare mein kya pata hai", " learn workflow "),
        ("is project ke baare me kya pata hai", " learn workflow "),
        ("project ke baare mein kya pata", " learn workflow "),
        ("is project ke baare mein", " learn workflow "),
        ("iss project ke baare mein", " learn workflow "),
        ("ke baare mein", " explain "),
        ("is project mein kya karte hain", " learn workflow "),
        ("is project me kya karte hain", " learn workflow "),
        ("iss project mein kya karte hain", " learn workflow "),
        ("iss project me kya karte hain", " learn workflow "),
        ("project mein kya karte hain", " learn workflow "),
        ("project me kya karte hain", " learn workflow "),
        ("kya karte hain", " learn workflow "),
        ("kya karta hai", " learn workflow "),
        ("project ka kaam kya hai", " learn workflow "),
        ("video editor samjho", " learn workflow "),
        ("project samjho", " learn workflow "),
        ("workflow samjho", " learn workflow "),
        ("project ka workflow", " learn workflow "),
        ("project ko detail mein samjhao", " deep explain "),
        ("detail mein samjhao", " deep explain "),
        ("is project mein kya sudhar karein", " improve project "),
        ("iss project mein kya sudhar karein", " improve project "),
        ("is project me kya sudhar karein", " improve project "),
        ("kya sudhar karein", " improve project "),
        ("kaise sudharein", " improve project "),
        ("kya add kar sakta hoon", " brainstorm ideas "),
        ("kya add kar sakti hoon", " brainstorm ideas "),
        ("kya add kar sakte hain", " brainstorm ideas "),
        ("kya naya add karein", " brainstorm ideas "),
        ("kya jodein", " brainstorm ideas "),
        ("ideas do", " brainstorm ideas "),
        ("idea do", " brainstorm ideas "),
        ("samjho", " understand "),
        ("errors dhoondo", " find errors "),
        ("errors dhundo", " find errors "),
        ("error dhoondo", " find errors "),
        ("error dhundo", " find errors "),
        ("bugs nikalo", " find bugs "),
        ("bug nikalo", " find bugs "),
        ("bugs dhoondo", " find bugs "),
        ("bugs dhundo", " find bugs "),
        ("issues nikalo", " find issues "),
        ("issues dhoondo", " find issues "),
        ("errors batao", " build errors "),
        ("error batao", " build errors "),
        ("bugs batao", " find bugs "),
        ("errors check karo", " build errors "),
        ("compile check karo", " compile "),
        ("compile karo", " compile "),
        ("build check karo", " verify build "),
        ("project dekho", " verify build "),
        ("folder dekho", " verify build "),
        ("workspace dekho", " verify build "),
        ("check karo", " verify build "),
        ("chack karo", " verify build "),
        ("cek karo", " verify build "),
        ("audit karo", " verify build "),
        ("scan karo", " verify build "),
        ("inspect karo", " verify build "),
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
        ("dhoondo", " search "),
        ("dhoondho", " search "),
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

/// Formats conversational replies in Hindi, Hinglish, or English with optional workspace name awareness.
pub fn format_conversational_reply_with_workspace(
    locale: ReplyLocale,
    kind: ConversationalKind,
    workspace_name: Option<&str>,
    active_file: Option<&str>,
    role_label: Option<&str>,
    detail: Option<&str>,
) -> String {
    let file_short = active_file
        .and_then(|p| p.replace('\\', "/").rsplit('/').next().map(str::to_owned))
        .filter(|s| !s.is_empty());
    let ws_label = workspace_name.map(str::trim).filter(|s| !s.is_empty());

    match (locale, kind) {
        (ReplyLocale::HindiDevanagari, ConversationalKind::Greeting) => match (ws_label, file_short, role_label) {
            (Some(ws), Some(name), Some(role)) => format!(
                "नमस्ते! सक्रिय कार्यक्षेत्र {ws} है और {name} ({role}) खुला है। बताइए क्या मदद करूँ?"
            ),
            (Some(ws), Some(name), None) => format!(
                "नमस्ते! सक्रिय कार्यक्षेत्र {ws} है और {name} खुला है। बताइए क्या मदद करूँ?"
            ),
            (Some(ws), None, _) => format!(
                "नमस्ते! सक्रिय कार्यक्षेत्र {ws} लोड है। बताइए आज क्या काम करना है?"
            ),
            (None, Some(name), Some(role)) => format!(
                "नमस्ते! अभी {name} ({role}) खुला है। बताइए क्या देखना, बदलना या बनाना है?"
            ),
            (None, Some(name), None) => format!("नमस्ते! अभी {name} खुला है। बताइए क्या मदद करूँ?"),
            _ => "नमस्ते! बताइए आज किस फ़ाइल या काम में मदद करूँ?".to_owned(),
        },
        (ReplyLocale::Hinglish, ConversationalKind::Greeting) => match (ws_label, file_short, role_label) {
            (Some(ws), Some(name), Some(role)) => format!(
                "Namaste! Active workspace {ws} hai aur {name} ({role}) khula hai. Batayein kya madad karun?"
            ),
            (Some(ws), Some(name), None) => format!(
                "Namaste! Active workspace {ws} hai aur {name} khula hai. Batayein kya madad karun?"
            ),
            (Some(ws), None, _) => format!(
                "Namaste! Active workspace {ws} load hai. Batayein kis file ya kaam mein madad karun?"
            ),
            (None, Some(name), Some(role)) => format!(
                "Namaste! Abhi {name} ({role}) khula hai. Batayein kya inspect, edit, ya create karna hai?"
            ),
            (None, Some(name), None) => format!("Namaste! Abhi {name} khula hai. Batayein kya karna hai?"),
            _ => "Namaste! Batayein kis file ya kaam mein madad karun?".to_owned(),
        },
        (ReplyLocale::English, ConversationalKind::Greeting) => match (ws_label, file_short, role_label) {
            (Some(ws), Some(name), Some(role)) => format!(
                "Hi! Active workspace is {ws} with {name} ({role}) open. Tell me what you'd like to do."
            ),
            (Some(ws), Some(name), None) => format!(
                "Hi! Active workspace is {ws} with {name} open. How can I help?"
            ),
            (Some(ws), None, _) => format!(
                "Hi! Active workspace is {ws}. What would you like to work on?"
            ),
            (None, Some(name), Some(role)) => format!(
                "Hi! I have {name} ({role}) open if you want to inspect or update it, or tell me what else you'd like to do."
            ),
            (None, Some(name), None) => format!("Hi! I have {name} open. Tell me what you'd like to do."),
            _ => "Hi! How can I help you today?".to_owned(),
        },

        (ReplyLocale::HindiDevanagari, ConversationalKind::Identity) => {
            "मैं आपका लोकल कोडिंग वर्कबेंच सहायक हूँ। मैं फ़ाइलें पढ़, बदल और बना सकता हूँ, प्रोजेक्ट का काम और वर्कफ़्लो समझा सकता हूँ, कंपाइल स्कैन से एरर जाँच सकता हूँ, और बदलावों का डिफ़ रिव्यू तैयार कर सकता हूँ।".to_owned()
        }
        (ReplyLocale::Hinglish, ConversationalKind::Identity) => {
            "Main aapka local coding workbench assistant hoon. Main files read, edit aur create kar sakta hoon, project ka domain aur workflow samjha sakta hoon, compile scan se errors check kar sakta hoon, aur diff review stage kar sakta hoon.".to_owned()
        }
        (ReplyLocale::English, ConversationalKind::Identity) => {
            "I'm your local coding workbench assistant. I can read, edit, or create files, summarize the project's purpose and workflow, run compile diagnostics scans, and stage diff reviews.".to_owned()
        }

        (ReplyLocale::HindiDevanagari, ConversationalKind::ProjectKnowledge) => {
            if let Some(info) = detail.filter(|s| !s.trim().is_empty()) {
                info.to_owned()
            } else {
                "अभी कोई प्रोजेक्ट फ़ोल्डर या फ़ाइलें लोड नहीं हैं। बाईं ओर से फ़ोल्डर खोलें या नई फ़ाइल बनाएँ।".to_owned()
            }
        }
        (ReplyLocale::Hinglish, ConversationalKind::ProjectKnowledge) => {
            if let Some(info) = detail.filter(|s| !s.trim().is_empty()) {
                info.to_owned()
            } else {
                "Abhi koi project folder ya files load nahi hain. Left side se Open Folder karke folder kholein ya nayi file banayein.".to_owned()
            }
        }
        (ReplyLocale::English, ConversationalKind::ProjectKnowledge) => {
            if let Some(info) = detail.filter(|s| !s.trim().is_empty()) {
                info.to_owned()
            } else {
                "No project folder or files are loaded yet. Open a folder from the Explorer or create a file so I can inspect the project.".to_owned()
            }
        }

        (ReplyLocale::HindiDevanagari, ConversationalKind::Acknowledgment) => {
            "ठीक है! बताइए अगला काम क्या करना है।".to_owned()
        }
        (ReplyLocale::Hinglish, ConversationalKind::Acknowledgment) => {
            "Theek hai! Batayein aage kya karna hai.".to_owned()
        }
        (ReplyLocale::English, ConversationalKind::Acknowledgment) => {
            "Got it! Let me know what you'd like to do next.".to_owned()
        }

        (ReplyLocale::HindiDevanagari, ConversationalKind::Thanks) => {
            "स्वागत है! बताइए अगला काम क्या करना है।".to_owned()
        }
        (ReplyLocale::Hinglish, ConversationalKind::Thanks) => {
            "Shukriya! Batayein aage kya karna hai.".to_owned()
        }
        (ReplyLocale::English, ConversationalKind::Thanks) => {
            "You're welcome! Let me know what you'd like to do next.".to_owned()
        }

        (ReplyLocale::HindiDevanagari, ConversationalKind::Wellbeing) => match ws_label {
            Some(ws) => format!("मैं बिल्कुल ठीक हूँ! सक्रिय कार्यक्षेत्र {ws} तैयार है। बताइए क्या करना है?"),
            None => "मैं बिल्कुल ठीक हूँ और मदद के लिए तैयार हूँ। बताइए क्या करना है?".to_owned(),
        },
        (ReplyLocale::Hinglish, ConversationalKind::Wellbeing) => match ws_label {
            Some(ws) => format!("Main bilkul theek hoon! Active workspace {ws} ready hai. Batayein kya madad karun?"),
            None => "Main bilkul theek hoon aur madad ke liye ready hoon. Batayein kya madad karun?".to_owned(),
        },
        (ReplyLocale::English, ConversationalKind::Wellbeing) => match ws_label {
            Some(ws) => format!("Doing well and ready to help with {ws}. What would you like to do?"),
            None => "Doing well and ready to help. What would you like to work on?".to_owned(),
        },

        (ReplyLocale::HindiDevanagari, ConversationalKind::Help) => {
            "किसी फ़ाइल को देखने या बदलने, नई फ़ाइल बनाने (जैसे \"नई txt फ़ाइल बनाओ\"), कोड खोजने, या बिल्ड जाँचने के लिए लिखें।".to_owned()
        }
        (ReplyLocale::Hinglish, ConversationalKind::Help) => {
            "Kisi file ko padhne ya edit karne, nayi file banane (jaise \"naya txt file banao\"), symbol search karne, ya build check karne ke liye likhein.".to_owned()
        }
        (ReplyLocale::English, ConversationalKind::Help) => {
            "Ask me to inspect or edit a file, create a new file (for example \"create notes.txt\"), search for a symbol, or check the build.".to_owned()
        }

        (locale, ConversationalKind::CodingGuidance) => {
            if let Some(answer) = detail.filter(|s| !s.trim().is_empty()) {
                answer.to_owned()
            } else {
                format_conversational_reply_with_workspace(
                    locale,
                    ConversationalKind::General,
                    workspace_name,
                    active_file,
                    role_label,
                    None,
                )
            }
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

        (ReplyLocale::HindiDevanagari, ConversationalKind::General) => match (ws_label, file_short, role_label) {
            (_, Some(name), Some(role)) => format!(
                "अभी {name} ({role}) खुला है। आप इस फ़ाइल के बारे में पूछ सकते हैं, बदलाव बता सकते हैं, या कोई कोडिंग प्रश्न पूछ सकते हैं।"
            ),
            (Some(ws), None, _) => format!(
                "सक्रिय कार्यक्षेत्र {ws} खुला है। आप प्रोजेक्ट का उद्देश्य, फ़ाइलें, कंपाइल जाँच, या कोई कोडिंग प्रश्न पूछ सकते हैं।"
            ),
            _ => "कृपया थोड़ा स्पष्ट बताएँ कि आप क्या करना चाहते हैं—आप कोई कोडिंग प्रश्न पूछ सकते हैं या काम करने के लिए कोई फ़ोल्डर खोल सकते हैं।".to_owned(),
        },
        (ReplyLocale::Hinglish, ConversationalKind::General) => match (ws_label, file_short, role_label) {
            (_, Some(name), Some(role)) => format!(
                "Abhi {name} ({role}) khula hai. Aap is file ke baare mein poochh sakte hain, edit bata sakte hain, ya koi coding sawal poochh sakte hain."
            ),
            (Some(ws), None, _) => format!(
                "Active workspace {ws} open hai. Aap is project ka kaam, files, compile scan, ya koi coding sawal poochh sakte hain."
            ),
            _ => "Thoda clear batayein kya karna hai—aap koi coding sawal poochh sakte hain ya folder kholkar project check kara sakte hain.".to_owned(),
        },
        (ReplyLocale::English, ConversationalKind::General) => match (ws_label, file_short, role_label) {
            (_, Some(name), Some(role)) => format!(
                "I have {name} ({role}) open. You can ask about this file, request a change, or ask a general coding question."
            ),
            (Some(ws), None, _) => format!(
                "Workspace {ws} is active. You can ask what this project does, check a specific file, run a compile scan, or ask a coding question."
            ),
            _ => "Could you share a bit more detail? You can ask a coding question or open a project folder so I can inspect it.".to_owned(),
        },
    }
}

/// Formats conversational replies in Hindi, Hinglish, or English cleanly.
pub fn format_conversational_reply(
    locale: ReplyLocale,
    kind: ConversationalKind,
    active_file: Option<&str>,
    role_label: Option<&str>,
    detail: Option<&str>,
) -> String {
    format_conversational_reply_with_workspace(locale, kind, None, active_file, role_label, detail)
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
        assert_eq!(
            detect_locale("tell me what this project does"),
            ReplyLocale::English
        );
        assert_eq!(detect_locale("kya haal"), ReplyLocale::Hinglish);
        assert_eq!(detect_locale("tum kya kar sakte ho"), ReplyLocale::Hinglish);
        assert_eq!(detect_locale("samajh gaya"), ReplyLocale::Hinglish);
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

        assert_eq!(detect_locale("project dekho"), ReplyLocale::Hinglish);
        let dekho = normalize_for_intent_routing("project dekho");
        assert!(dekho.to_ascii_lowercase().contains("verify build"));

        assert_eq!(detect_locale("workflow samjho"), ReplyLocale::Hinglish);
        let wf = normalize_for_intent_routing("workflow samjho");
        assert!(wf.to_ascii_lowercase().contains("learn workflow"));

        assert_eq!(
            detect_locale("is project mein kya karte hain"),
            ReplyLocale::Hinglish
        );
        let purpose_hi = normalize_for_intent_routing("is project mein kya karte hain");
        assert!(purpose_hi.to_ascii_lowercase().contains("learn workflow"));

        assert_eq!(detect_locale("video editor samjho"), ReplyLocale::Hinglish);
        let vid_hi = normalize_for_intent_routing("video editor samjho");
        assert!(vid_hi.to_ascii_lowercase().contains("learn workflow"));

        let err = normalize_for_intent_routing("errors batao");
        assert!(err.to_ascii_lowercase().contains("build errors"));

        assert_eq!(detect_locale("errors dhoondo"), ReplyLocale::Hinglish);
        let dhoondo = normalize_for_intent_routing("errors dhoondo");
        assert!(dhoondo.to_ascii_lowercase().contains("find errors"));

        assert_eq!(detect_locale("bugs nikalo"), ReplyLocale::Hinglish);
        let nikalo = normalize_for_intent_routing("bugs nikalo");
        assert!(nikalo.to_ascii_lowercase().contains("find bugs"));

        assert_eq!(
            detect_locale("Is project mein kya sudhar karein?"),
            ReplyLocale::Hinglish
        );
        let sudhar = normalize_for_intent_routing("Is project mein kya sudhar karein?");
        assert!(sudhar.to_ascii_lowercase().contains("improve project"));
    }

    #[test]
    fn formats_localized_conversational_and_action_replies() {
        let hi = format_conversational_reply_with_workspace(
            ReplyLocale::HindiDevanagari,
            ConversationalKind::Greeting,
            Some("NovaCut"),
            None,
            None,
            None,
        );
        assert!(hi.contains("नमस्ते"));
        assert!(hi.contains("NovaCut"));

        let gen = format_conversational_reply(
            ReplyLocale::English,
            ConversationalKind::General,
            None,
            None,
            None,
        );
        assert!(!gen.contains("Ask me to inspect or edit a file"));

        let help = format_conversational_reply(
            ReplyLocale::English,
            ConversationalKind::Help,
            None,
            None,
            None,
        );
        assert!(help.contains("Ask me to inspect or edit a file"));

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

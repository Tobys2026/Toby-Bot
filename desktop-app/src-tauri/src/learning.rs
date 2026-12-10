use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

/// Serialises read-modify-write cycles on USER.md / MEMORY.md (chat, Discord, the memory
/// tool and background learning can all write at once).
static MEMORY_LOCK: Mutex<()> = Mutex::new(());

fn lock_memory() -> std::sync::MutexGuard<'static, ()> {
    MEMORY_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LearnedFactEvent {
    pub fact: String,
    pub target: String, // "user" or "memory"
    pub category: String,
}

pub fn get_memories_dir() -> PathBuf {
    let dir = crate::settings::data_dir().join("memories");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn get_user_profile_path() -> PathBuf {
    get_memories_dir().join("USER.md")
}

pub fn get_agent_memory_path() -> PathBuf {
    get_memories_dir().join("MEMORY.md")
}

pub fn init_memories_if_missing() {
    let user_path = get_user_profile_path();
    if !user_path.exists() {
        let initial_user = "\
# User Profile & Working Style
- Project: Building Toby Bot (local AI agent desktop app with voice, dispatch, and terminal).
- Workstation: Linux OS with NVIDIA RTX 5070 GPU (12GB GDDR7) and Ryzen 9 7950X.
- Style: Prefers direct, concise, high-signal technical candor with zero emojis.
- Architecture: Emphasizes maintainable, sensible engineering, anti-sycophantic evaluation, and copy-ready Markdown code blocks.
- Role Expectation: Serves as omniscient personal advisor and executive assistant (Jarvis-caliber intelligence, comprehensive problem-solving, strategic guidance, daily planning, and proactive advisory across all domains).
";
        let _ = std::fs::write(&user_path, initial_user);
    }

    let memory_path = get_agent_memory_path();
    if !memory_path.exists() {
        let initial_memory = "\
# Agent Notes, Project Architecture & Learned Rules
- Desktop App: Built using Tauri v2, pure Vanilla JS, CSS design tokens, and xterm.js terminal.
- Inference Engine: Local Ollama on localhost:11434 with dynamic VRAM pre-warming.
- Audio Pipeline: Kokoro v1.0 ONNX text-to-speech engine and faster-whisper local STT.
- Operational Directive: Operate as an omniscient, all-domain personal advisor and executive assistant (Jarvis-caliber know-it-all capability) adhering strictly to composed, emoji-free, anti-sycophantic candor.
- Rule Auto-Injection: When dispatching coding tasks to Claude Code or Antigravity, automatically inject learned rules into target AGENTS.md.
";
        let _ = std::fs::write(&memory_path, initial_memory);
    }
}

pub fn read_user_profile() -> String {
    init_memories_if_missing();
    std::fs::read_to_string(get_user_profile_path()).unwrap_or_default()
}

pub fn read_agent_memory() -> String {
    init_memories_if_missing();
    std::fs::read_to_string(get_agent_memory_path()).unwrap_or_default()
}

/// One memory entry and the lines it occupies (`start..end`).
///
/// These files are shared with hermes-agent, which separates entries with a line holding only
/// `§`. This app writes `- ` bullets. Both are read: bullets are always entries, and in a file
/// that uses `§`, the remaining prose between separators forms one entry per block.
struct Entry {
    start: usize,
    end: usize,
    text: String,
}

const SEPARATOR: &str = "§";

fn is_bullet(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("- ") || t.starts_with("* ")
}

fn uses_separators(content: &str) -> bool {
    content.lines().any(|l| l.trim() == SEPARATOR)
}

fn parse_entries(content: &str) -> Vec<Entry> {
    let lines: Vec<&str> = content.lines().collect();
    let sep_mode = uses_separators(content);
    let mut out = Vec::new();
    let mut prose: Option<(usize, usize, Vec<&str>)> = None;
    let flush = |prose: &mut Option<(usize, usize, Vec<&str>)>, out: &mut Vec<Entry>| {
        if let Some((start, end, parts)) = prose.take() {
            let text = parts.join(" ").trim().to_string();
            if !text.is_empty() {
                out.push(Entry { start, end, text });
            }
        }
    };
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        if is_bullet(t) {
            flush(&mut prose, &mut out);
            let text = t[2..].trim().to_string();
            if !text.is_empty() {
                out.push(Entry {
                    start: i,
                    end: i + 1,
                    text,
                });
            }
        } else if t == SEPARATOR {
            flush(&mut prose, &mut out);
        } else if sep_mode && !t.is_empty() && !t.starts_with('#') {
            match prose.as_mut() {
                Some((_, end, parts)) => {
                    *end = i + 1;
                    parts.push(t);
                }
                None => prose = Some((i, i + 1, vec![t])),
            }
        }
    }
    flush(&mut prose, &mut out);
    out
}

pub fn parse_facts_from_markdown(content: &str) -> Vec<String> {
    parse_entries(content).into_iter().map(|e| e.text).collect()
}

fn same_fact(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim()) || a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn has_fact(content: &str, fact: &str) -> bool {
    parse_entries(content).iter().any(|e| same_fact(&e.text, fact))
}

pub fn is_valid_fact(fact: &str) -> bool {
    let t = fact.trim();
    if t.len() < 3 || t.len() > 240 {
        return false;
    }
    if t.contains('\n') || t.contains('\r') {
        return false;
    }
    // Template placeholders echoed back by the extractor model, e.g. "<short concise rule>".
    if t.contains('<') || t.contains('>') {
        return false;
    }
    let lower = t.to_lowercase();
    // Filter out typical AI chat leakage and conversational output
    !(lower.contains("hermes:")
        || lower.contains("toby bot:")
        || lower.contains("toby:")
        || lower.contains("assistant:")
        || lower.contains("user:")
        || lower.contains("```")
        || lower.contains("existing known facts")
        || lower.contains("here's a simple")
        || lower.contains("here is a simple")
        || lower.contains("vnc server")
        || lower.contains("you can save this script")
        || lower.contains("yes, you can")
        || lower.starts_with("none")
        || lower.starts_with("sure, ")
        || lower.starts_with("here is ")
        || lower.starts_with("http://")
        || lower.starts_with("https://"))
}

fn memory_path(target: &str) -> PathBuf {
    if target == "memory" {
        get_agent_memory_path()
    } else {
        get_user_profile_path()
    }
}

/// Writes a memory file (whole content) under the memory lock.
pub fn write_memory_file(path: &Path, content: &str) -> Result<(), String> {
    let _guard = lock_memory();
    crate::settings::write_private(path, content)
}

pub fn append_fact(app: &AppHandle, fact: &str, target: &str) -> Result<Vec<String>, String> {
    init_memories_if_missing();
    let single_line = fact.lines().next().unwrap_or("").trim();
    let cleaned = single_line
        .trim_start_matches("- ")
        .trim_start_matches("* ")
        .trim_start_matches("• ")
        .trim();

    if !is_valid_fact(cleaned) {
        return Err("Fact rejected: Invalid format, length, or contains noise".to_string());
    }

    let path = memory_path(target);
    let _guard = lock_memory();
    let mut content = std::fs::read_to_string(&path).unwrap_or_default();

    if has_fact(&content, cleaned) {
        return Ok(parse_facts_from_markdown(&content));
    }

    if !content.ends_with('\n') && !content.is_empty() {
        content.push('\n');
    }
    if uses_separators(&content) {
        // Keep hermes-agent's format in a file it owns.
        content.push_str(SEPARATOR);
        content.push('\n');
        content.push_str(cleaned);
    } else {
        content.push_str(&format!("- {cleaned}"));
    }
    content.push('\n');

    crate::settings::write_private(&path, &content).map_err(|e| format!("Failed to append fact: {e}"))?;

    let _ = app.emit("context-updated", ());
    Ok(parse_facts_from_markdown(&content))
}

/// Removes separator lines left dangling at the start or end, or doubled, after a deletion.
fn tidy_separators(lines: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for line in lines {
        if line.trim() == SEPARATOR {
            let prev_meaningful = out.iter().rev().find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'));
            if prev_meaningful.is_none_or(|l| l.trim() == SEPARATOR) {
                continue;
            }
        }
        out.push(line);
    }
    while out.last().is_some_and(|l| l.trim().is_empty() || l.trim() == SEPARATOR) {
        out.pop();
    }
    out
}

fn delete_entry(app: &AppHandle, target: &str, pick: impl Fn(&[Entry]) -> Option<usize>) -> Result<Vec<String>, String> {
    init_memories_if_missing();
    let path = memory_path(target);
    let _guard = lock_memory();
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    let entries = parse_entries(&content);
    let idx = pick(&entries).ok_or("That entry no longer exists; refresh and try again")?;
    let entry = &entries[idx];
    let lines: Vec<String> = content
        .lines()
        .enumerate()
        .filter(|(i, _)| *i < entry.start || *i >= entry.end)
        .map(|(_, l)| l.to_string())
        .collect();
    let new_content = tidy_separators(lines).join("\n") + "\n";
    crate::settings::write_private(&path, &new_content).map_err(|e| format!("Failed to update file: {e}"))?;
    let _ = app.emit("context-updated", ());
    Ok(parse_facts_from_markdown(&new_content))
}

pub fn delete_fact_by_index(app: &AppHandle, index: usize, target: &str) -> Result<Vec<String>, String> {
    delete_entry(app, target, |entries| (index < entries.len()).then_some(index))
}

pub fn delete_fact_by_text(app: &AppHandle, fact: &str, target: &str) -> Result<Vec<String>, String> {
    delete_entry(app, target, |entries| entries.iter().position(|e| same_fact(&e.text, fact)))
}

/// Splits prose into sentences (on `.`, `!`, `?` followed by whitespace, and on newlines),
/// skipping fenced code. Returns each sentence and whether it was a question.
fn sentences(text: &str) -> Vec<(String, bool)> {
    let prose: String = text.split("```").step_by(2).collect::<Vec<_>>().join("\n");
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = prose.chars().peekable();
    while let Some(c) = chars.next() {
        let ends = match c {
            '\n' => true,
            '.' | '!' | '?' => chars.peek().is_none_or(|n| n.is_whitespace()),
            _ => false,
        };
        if c != '\n' {
            current.push(c);
        }
        if ends {
            let s = current.trim().to_string();
            if !s.is_empty() {
                out.push((s, c == '?'));
            }
            current.clear();
        }
    }
    let s = current.trim().to_string();
    if !s.is_empty() {
        out.push((s, false));
    }
    out
}

pub fn extract_immediate_facts_from_query(user_query: &str) -> Vec<(String, String, String)> {
    // Triggers only count at the start of a sentence: "never use X" is an instruction,
    // "why would you never use X?" or "I have a question" are not facts.
    // Longest first, so "remember that X" wins over a shorter overlapping trigger.
    const MEMORY_TRIGGERS: &[(&str, &str)] = &[
        ("make sure to always ", "rule"),
        ("from now on, ", "rule"),
        ("from now on ", "rule"),
        ("always prefer ", "rule"),
        ("our rule is ", "rule"),
        ("never use ", "negative_constraint"),
        ("never do ", "negative_constraint"),
        ("don't use ", "negative_constraint"),
        ("do not use ", "negative_constraint"),
        ("stop using ", "negative_constraint"),
        ("always use ", "rule"),
        ("always do ", "rule"),
        ("correction: ", "correction"),
        ("rule: ", "rule"),
    ];
    const USER_TRIGGERS: &[(&str, &str)] = &[
        ("i want you to remember that ", "profile"),
        ("i want you to remember ", "profile"),
        ("remember that ", "profile"),
        ("remember: ", "profile"),
        ("my preference is ", "preference"),
        ("my companion is ", "profile"),
        ("i am working on ", "project"),
        ("i'm working on ", "project"),
        ("my timezone is ", "timezone"),
        ("my project is ", "project"),
        ("i am building ", "project"),
        ("i'm building ", "project"),
        ("my pet is ", "profile"),
        ("my dog is ", "profile"),
        ("my cat is ", "profile"),
        ("my goal is ", "goal"),
        ("my stack is ", "stack"),
        ("my gpu is ", "hardware"),
        ("my name is ", "identity"),
        ("my role is ", "identity"),
        ("i prefer ", "preference"),
        ("call me ", "identity"),
    ];
    const FILLERS: &[&str] = &[
        "please ",
        "also ",
        "and ",
        "btw ",
        "ok ",
        "okay ",
        "hermes, ",
        "hey hermes, ",
        "toby, ",
        "hey toby, ",
        "note: ",
    ];
    const SKIP_STARTS: &[&str] = &[
        "when ",
        "if ",
        "what ",
        "how ",
        "some key facts",
        "some facts",
        "key facts",
        "facts about",
        "things about",
        "details about",
        "my details",
    ];

    let mut candidates: Vec<(String, String, String)> = Vec::new();
    for (sentence, is_question) in sentences(user_query) {
        if is_question {
            continue;
        }
        // ASCII lowering keeps byte offsets identical to `sentence`, so slicing stays on char
        // boundaries (full Unicode lowering can change lengths, e.g. "İ").
        let mut lower = sentence.to_ascii_lowercase();
        let mut offset = 0;
        while let Some(f) = FILLERS.iter().find(|f| lower[offset..].starts_with(**f)) {
            offset += f.len();
        }
        lower = lower[offset..].to_string();
        let original = &sentence[offset..];

        let matched = MEMORY_TRIGGERS
            .iter()
            .map(|(t, c)| (*t, *c, "memory"))
            .chain(USER_TRIGGERS.iter().map(|(t, c)| (*t, *c, "user")))
            .filter(|(t, _, _)| lower.starts_with(t))
            .max_by_key(|(t, _, _)| t.len());
        let Some((trigger, category, target)) = matched else { continue };

        let rest = original[trigger.len()..]
            .trim()
            .trim_start_matches(':')
            .trim()
            .trim_end_matches(['.', '!'])
            .trim();
        if rest.len() < 3 || rest.len() > 240 {
            continue;
        }
        let rest_lower = rest.to_lowercase();
        if SKIP_STARTS.iter().any(|s| rest_lower.starts_with(s)) || matches!(rest_lower.as_str(), "this" | "that" | "everything") {
            continue;
        }
        // Clean trailing clauses like "and i want you to remember who he is"
        let cleaned = ["and i want you to remember", "and remember that"]
            .iter()
            .find_map(|c| rest.to_ascii_lowercase().find(c).map(|p| rest[..p].trim()))
            .unwrap_or(rest);

        let fact = if target == "memory" {
            format!("Rule: {trigger}{cleaned}")
        } else if trigger.contains("remember") {
            format!("Remember: {cleaned}")
        } else {
            format!("{trigger}{cleaned}")
        };
        candidates.push((fact, target.to_string(), category.to_string()));
    }
    candidates
}

pub fn pre_extract_immediate_facts(app: &AppHandle, user_query: &str) {
    for (fact, target, category) in extract_immediate_facts_from_query(user_query) {
        if !is_valid_fact(&fact) {
            continue;
        }
        let current = if target == "memory" {
            read_agent_memory()
        } else {
            read_user_profile()
        };
        if has_fact(&current, &fact) {
            continue;
        }
        if append_fact(app, &fact, &target).is_ok() {
            let _ = app.emit(
                "context-learned",
                LearnedFactEvent {
                    fact: fact.clone(),
                    target,
                    category,
                },
            );
        }
    }
}

/// Worth asking the model whether a message states a lasting fact: first-person prose of
/// moderate length, not code, commands or pasted logs.
fn worth_llm_extraction(query: &str) -> bool {
    let q = query.trim();
    if q.len() < 20 || q.len() > 1500 || q.starts_with('/') || q.contains("```") {
        return false;
    }
    let lower = format!(" {} ", q.to_lowercase());
    [" i ", " i'm ", " i've ", " my ", " me ", " mine "]
        .iter()
        .any(|m| lower.contains(m))
}

/// Background learning after a reply. Explicit statements were already saved by
/// `pre_extract_immediate_facts`; this only asks the model about implicit ones.
pub async fn process_conversation_learning(app: AppHandle, user_query: String, assistant_reply: String, model: String) {
    if !extract_immediate_facts_from_query(&user_query).is_empty() || !worth_llm_extraction(&user_query) {
        return;
    }
    let existing_user = read_user_profile();
    let existing_memory = read_agent_memory();
    let prompt = format!(
        "You are Toby Bot's persistent intelligence extractor. Analyze this exchange:\n\
        User: \"{}\"\n\
        Assistant: \"{}\"\n\n\
        Known User Info:\n{}\n\n\
        Known System Rules:\n{}\n\n\
        Did the user state a NEW permanent rule, correction, preference, or fact about themselves?\n\
        Rules:\n\
        - If not, output exactly NONE\n\
        - For a coding rule, correction or technical constraint: a line starting with [MEMORY] followed by the rule in a few words\n\
        - For a personal fact (profile, hardware, role, goal): a line starting with [USER] followed by the fact in a few words\n\
        Do NOT output code, disclaimers, placeholders, or assistant speech.",
        user_query.replace('"', "\\\""),
        assistant_reply.chars().take(200).collect::<String>().replace('"', "\\\""),
        existing_user.chars().take(300).collect::<String>(),
        existing_memory.chars().take(300).collect::<String>()
    );

    // Same num_ctx and keep_alive as chat turns: anything else makes Ollama reload the model
    // (or unload it sooner) right after every reply.
    let mut payload = serde_json::json!({
        "model": model,
        "prompt": prompt,
        "stream": false,
        "keep_alive": crate::agent::KEEP_ALIVE,
        "options": {
            "temperature": 0.1,
            "num_predict": 100,
            "num_ctx": crate::settings::get().num_ctx
        }
    });
    // Thinking would spend the whole num_predict budget before answering.
    if let Some(think) = crate::agent::think_param(&model, false) {
        payload["think"] = serde_json::json!(think);
    }

    let mut candidates: Vec<(String, String, String)> = Vec::new();
    let response = crate::http()
        .post("http://localhost:11434/api/generate")
        .json(&payload)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await;
    if let Ok(res) = response {
        if let Ok(val) = res.json::<serde_json::Value>().await {
            let text = val.get("response").and_then(|r| r.as_str()).unwrap_or("").trim().to_string();
            if !text.contains("NONE") {
                for line in text.lines().map(str::trim) {
                    if let Some(fact) = line.strip_prefix("[MEMORY]") {
                        candidates.push((fact.trim().to_string(), "memory".into(), "rule".into()));
                    } else if let Some(fact) = line.strip_prefix("[USER]") {
                        candidates.push((fact.trim().to_string(), "user".into(), "profile".into()));
                    }
                }
            }
        }
    }

    for (raw_fact, target, category) in candidates {
        let clean = raw_fact.trim_start_matches("- ").trim_start_matches("* ").trim();
        if !is_valid_fact(clean) {
            continue;
        }
        let current = if target == "memory" {
            read_agent_memory()
        } else {
            read_user_profile()
        };
        if has_fact(&current, clean) {
            continue;
        }
        if append_fact(&app, clean, &target).is_ok() {
            let _ = app.emit(
                "context-learned",
                LearnedFactEvent {
                    fact: clean.to_string(),
                    target,
                    category,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(q: &str) -> Vec<String> {
        extract_immediate_facts_from_query(q).into_iter().map(|f| f.0).collect()
    }

    #[test]
    fn explicit_statements_are_learned_once() {
        assert_eq!(facts("My name is Sam."), vec!["my name is Sam"]);
        assert_eq!(facts("Please remember that I use fish."), vec!["Remember: I use fish"]);
        assert_eq!(facts("Never use tabs in Rust files"), vec!["Rule: never use tabs in Rust files"]);
        assert_eq!(
            facts("Thanks. From now on, answer in British English."),
            vec!["Rule: from now on, answer in British English"]
        );
    }

    #[test]
    fn conversation_is_not_mistaken_for_facts() {
        for q in [
            "I have a question about lifetimes",
            "Do you prefer React or Vue?",
            "What's wrong, why does it crash?",
            "Do you remember the bug from last week?",
            "Why would you never use unwrap?",
            "```\n// always use this helper\n```",
            "Can you call me back later",
        ] {
            assert!(facts(q).is_empty(), "should learn nothing from: {q}");
        }
    }

    #[test]
    fn unicode_before_a_trigger_does_not_panic() {
        assert!(facts("İstanbul. Remember that é is fine").iter().any(|f| f.contains('é')));
        let _ = facts("İİİ remember that");
    }

    #[test]
    fn placeholders_are_not_valid_facts() {
        assert!(!is_valid_fact("<short concise rule>"));
        assert!(!is_valid_fact("NONE"));
        assert!(is_valid_fact("Prefers fish over bash"));
    }

    #[test]
    fn both_memory_formats_are_read_and_deleted() {
        let bullets = "# Profile\n- likes tea\n- uses fish\n";
        assert_eq!(parse_facts_from_markdown(bullets), vec!["likes tea", "uses fish"]);

        let hermes = "First entry\nspans two lines\n§\nSecond entry\n§\n- a bullet\n";
        assert_eq!(
            parse_facts_from_markdown(hermes),
            vec!["First entry spans two lines", "Second entry", "a bullet"]
        );

        let entries = parse_entries(hermes);
        let second = &entries[1];
        let lines: Vec<String> = hermes
            .lines()
            .enumerate()
            .filter(|(i, _)| *i < second.start || *i >= second.end)
            .map(|(_, l)| l.to_string())
            .collect();
        let tidied = tidy_separators(lines).join("\n");
        assert_eq!(parse_facts_from_markdown(&tidied), vec!["First entry spans two lines", "a bullet"]);
        assert_eq!(tidied.matches('§').count(), 1);
    }
}

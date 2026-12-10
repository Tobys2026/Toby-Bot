//! Learning to write code the way the user wants, from what they do with Toby Bot's changes:
//! changes they reject (and why), changes they accept and then rewrite, reverts, and
//! corrections they type in the Code view.
//!
//! Every event goes to `~/.tobybot/coding_feedback.jsonl`. Feedback with a reason is distilled
//! straight away into a short rule; reasonless rejections and rewrites are mined in batches
//! for a consistent preference. Rules live in `~/.tobybot/memories/CODING.md`, one section per
//! language, and they (plus the latest corrections, as examples) go into every coding prompt
//! and into AGENTS.md for dispatched agents.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

static LOCK: Mutex<()> = Mutex::new(());
/// Reasonless events for one language before asking the model for a pattern.
const MINE_AFTER: usize = 4;
const MAX_EVENTS: usize = 2000;
const MAX_RULES_PER_SECTION: usize = 40;
const SNIPPET: usize = 700;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FeedbackEvent {
    pub at: String,
    /// Rules section: a language key ("python", "rust"...) or "general".
    pub lang: String,
    /// accepted | rejected | rewritten | reverted | comment
    pub kind: String,
    pub file: String,
    /// The code before Toby Bot's change.
    #[serde(default)]
    pub before: String,
    /// What Toby Bot proposed.
    #[serde(default)]
    pub proposed: String,
    /// What the user turned it into (rewritten).
    #[serde(default)]
    pub user_version: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub processed: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct FeedbackStats {
    pub accepted: usize,
    pub rejected: usize,
    pub rewritten: usize,
    pub reverted: usize,
    pub comments: usize,
    pub rules: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleSection {
    pub section: String,
    pub rules: Vec<String>,
}

fn log_path() -> PathBuf {
    crate::settings::data_dir().join("coding_feedback.jsonl")
}

pub fn rules_path() -> PathBuf {
    crate::learning::get_memories_dir().join("CODING.md")
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn snippet(s: &str) -> String {
    crate::tools::truncate(s.trim_matches('\n'), SNIPPET)
}

/// Section key for a file name or language id; "general" when unknown.
pub fn section_for(name: Option<&str>, language: Option<&str>) -> String {
    crate::code::Lang::detect(name, language, "")
        .map(|l| l.rules_key().to_string())
        .unwrap_or_else(|| "general".into())
}

// --- events ------------------------------------------------------------------------------

fn read_events() -> Vec<FeedbackEvent> {
    std::fs::read_to_string(log_path())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn write_events(events: &[FeedbackEvent]) -> Result<(), String> {
    let start = events.len().saturating_sub(MAX_EVENTS);
    let body: String = events[start..]
        .iter()
        .filter_map(|e| serde_json::to_string(e).ok())
        .map(|l| l + "\n")
        .collect();
    crate::settings::write_private(&log_path(), &body)
}

fn append_event(e: &FeedbackEvent) -> Result<(), String> {
    let _g = lock();
    let mut events = read_events();
    events.push(e.clone());
    write_events(&events)
}

pub fn stats() -> FeedbackStats {
    let events = read_events();
    let count = |k: &str| events.iter().filter(|e| e.kind == k).count();
    FeedbackStats {
        accepted: count("accepted"),
        rejected: count("rejected"),
        rewritten: count("rewritten"),
        reverted: count("reverted"),
        comments: count("comment"),
        rules: all_rules().iter().map(|s| s.rules.len()).sum(),
    }
}

/// Records one piece of feedback and, in the background, learns from it.
pub fn record(app: &AppHandle, mut event: FeedbackEvent, model: Option<String>) {
    if event.at.is_empty() {
        event.at = chrono::Local::now().to_rfc3339();
    }
    event.before = snippet(&event.before);
    event.proposed = snippet(&event.proposed);
    event.user_version = snippet(&event.user_version);
    event.reason = crate::tools::truncate(event.reason.trim(), 600);
    // Acceptances only count towards stats.
    event.processed = event.kind == "accepted";
    if append_event(&event).is_err() || event.processed {
        return;
    }
    let app = app.clone();
    let model = model.unwrap_or_else(|| crate::settings::get().model);
    tauri::async_runtime::spawn(async move {
        if !event.reason.is_empty() {
            learn_from_reason(&app, &event, &model).await;
        } else {
            mine_patterns(&app, &event.lang, &model).await;
        }
    });
}

/// Before/after of the first changed block between two versions of a file (for reverts).
pub fn changed_region(before: &str, after: &str) -> (String, String) {
    let diff = similar::TextDiff::from_lines(before, after);
    for group in diff.grouped_ops(1) {
        let (mut old, mut new) = (String::new(), String::new());
        for op in &group {
            for change in diff.iter_changes(op) {
                match change.tag() {
                    similar::ChangeTag::Delete => old.push_str(change.value()),
                    similar::ChangeTag::Insert => new.push_str(change.value()),
                    similar::ChangeTag::Equal => {
                        old.push_str(change.value());
                        new.push_str(change.value());
                    }
                }
            }
        }
        if old != new {
            return (old, new);
        }
    }
    (String::new(), String::new())
}

// --- rules file --------------------------------------------------------------------------

const HEADER: &str =
    "# Coding rules learned from your feedback\nToby Bot follows these when writing or changing code. Edit or delete any that are wrong.\n";

fn parse_rules(content: &str) -> Vec<RuleSection> {
    let mut out: Vec<RuleSection> = Vec::new();
    for line in content.lines() {
        let t = line.trim();
        if let Some(name) = t.strip_prefix("## ") {
            out.push(RuleSection {
                section: name.trim().to_lowercase(),
                rules: Vec::new(),
            });
        } else if let Some(rule) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            if let Some(s) = out.last_mut() {
                if !rule.trim().is_empty() {
                    s.rules.push(rule.trim().to_string());
                }
            }
        }
    }
    out
}

fn render_rules(sections: &[RuleSection]) -> String {
    let mut out = HEADER.to_string();
    // "general" first, then languages alphabetically.
    let mut sorted: Vec<&RuleSection> = sections.iter().filter(|s| !s.rules.is_empty()).collect();
    sorted.sort_by_key(|s| (s.section != "general", s.section.clone()));
    for s in sorted {
        out.push_str(&format!("\n## {}\n", s.section));
        for r in &s.rules {
            out.push_str(&format!("- {r}\n"));
        }
    }
    out
}

pub fn all_rules() -> Vec<RuleSection> {
    parse_rules(&std::fs::read_to_string(rules_path()).unwrap_or_default())
}

fn near_duplicate(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || similar::TextDiff::from_chars(a.as_str(), b.as_str()).ratio() > 0.85
}

fn valid_rule(rule: &str) -> bool {
    let t = rule.trim();
    let lower = t.to_lowercase();
    (8..=220).contains(&t.len())
        && !t.contains('\n')
        && !t.contains("```")
        && !lower.starts_with("none")
        && !lower.starts_with("rule:")
        && !lower.contains("the assistant")
        && !lower.contains("[lang]")
        && !lower.contains("[general]")
}

/// Adds a rule unless it (or something very close) is already there. Returns whether it was added.
pub fn add_rule(section: &str, rule: &str) -> Result<bool, String> {
    let rule = rule.trim().trim_start_matches("- ").trim();
    if !valid_rule(rule) {
        return Err("Rule rejected: it must be one line between 8 and 220 characters".into());
    }
    let section = section.trim().to_lowercase();
    let _g = lock();
    let mut sections = all_rules();
    if sections
        .iter()
        .any(|s| (s.section == section || s.section == "general") && s.rules.iter().any(|r| near_duplicate(r, rule)))
    {
        return Ok(false);
    }
    match sections.iter_mut().find(|s| s.section == section) {
        Some(s) => {
            s.rules.push(rule.to_string());
            // Newer feedback reflects current preferences: the oldest rules go first.
            let excess = s.rules.len().saturating_sub(MAX_RULES_PER_SECTION);
            s.rules.drain(..excess);
        }
        None => sections.push(RuleSection {
            section,
            rules: vec![rule.to_string()],
        }),
    }
    crate::settings::write_private(&rules_path(), &render_rules(&sections))?;
    Ok(true)
}

pub fn remove_rule(section: &str, rule: &str) -> Result<(), String> {
    let _g = lock();
    let mut sections = all_rules();
    let s = sections
        .iter_mut()
        .find(|s| s.section == section.to_lowercase())
        .ok_or("No such section")?;
    let before = s.rules.len();
    s.rules.retain(|r| r != rule);
    if s.rules.len() == before {
        return Err("That rule no longer exists".into());
    }
    crate::settings::write_private(&rules_path(), &render_rules(&sections))
}

fn emit_learned(app: &AppHandle, section: &str, rule: &str) {
    let _ = app.emit(
        "context-learned",
        crate::learning::LearnedFactEvent {
            fact: rule.to_string(),
            target: "coding".into(),
            category: section.to_string(),
        },
    );
    let _ = app.emit("coding-rules-updated", ());
}

/// Saves a rule the user stated directly ("never use X" in the Code view).
pub fn add_explicit_rule(app: &AppHandle, section: &str, rule: &str) {
    if let Ok(true) = add_rule(section, rule) {
        emit_learned(app, section, rule);
    }
}

// --- prompts -----------------------------------------------------------------------------

/// Rules (general and for `section`) plus the latest corrections, for a coding prompt.
pub fn prompt_section(section: Option<&str>, max_chars: usize) -> String {
    let sections = all_rules();
    let mut lines: Vec<String> = Vec::new();
    for s in &sections {
        let wanted = s.section == "general" || section.is_none_or(|want| want == s.section);
        if wanted {
            let label = if s.section == "general" {
                String::new()
            } else {
                format!("[{}] ", s.section)
            };
            lines.extend(s.rules.iter().map(|r| format!("- {label}{r}")));
        }
    }
    let mut out = String::new();
    if !lines.is_empty() {
        out.push_str("## Coding rules learned from the user's feedback\nFollow these whenever you write or change code:\n");
        out.push_str(&lines.join("\n"));
    }
    // Concrete examples help small models more than abstract rules.
    if let Some(sec) = section {
        let events = read_events();
        let examples: Vec<String> = events
            .iter()
            .rev()
            .filter(|e| {
                e.lang == sec && !e.reason.is_empty() && matches!(e.kind.as_str(), "rejected" | "rewritten" | "comment" | "reverted")
            })
            .take(3)
            .map(|e| {
                let proposed = crate::tools::truncate(&e.proposed.replace('\n', "⏎"), 160);
                if proposed.is_empty() {
                    format!("- The user said: \"{}\"", crate::tools::truncate(&e.reason, 200))
                } else {
                    format!(
                        "- You proposed `{proposed}`; the user {} it: \"{}\"",
                        e.kind,
                        crate::tools::truncate(&e.reason, 200)
                    )
                }
            })
            .collect();
        if !examples.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str("## Recent corrections from the user (avoid repeating these mistakes)\n");
            out.push_str(&examples.join("\n"));
        }
    }
    crate::tools::truncate(&out, max_chars)
}

/// Every rule as a flat list (for AGENTS.md when dispatching).
pub fn rules_for_dispatch() -> Vec<String> {
    all_rules()
        .into_iter()
        .flat_map(|s| {
            let label = if s.section == "general" {
                String::new()
            } else {
                format!("[{}] ", s.section)
            };
            s.rules.into_iter().map(move |r| format!("{label}{r}"))
        })
        .collect()
}

// --- learning ----------------------------------------------------------------------------

async fn generate(prompt: &str, model: &str) -> Option<String> {
    let mut payload = serde_json::json!({
        "model": model,
        "prompt": prompt,
        "stream": false,
        "keep_alive": crate::agent::KEEP_ALIVE,
        "options": { "temperature": 0.1, "num_predict": 120, "num_ctx": crate::settings::get().num_ctx }
    });
    if let Some(think) = crate::agent::think_param(model, false) {
        payload["think"] = serde_json::json!(think);
    }
    let res = crate::http()
        .post("http://localhost:11434/api/generate")
        .json(&payload)
        .timeout(std::time::Duration::from_secs(90))
        .send()
        .await
        .ok()?;
    let v: serde_json::Value = res.json().await.ok()?;
    v.get("response").and_then(|r| r.as_str()).map(|s| s.trim().to_string())
}

/// `[LANG] rule` / `[GENERAL] rule` lines from the model's answer.
fn parse_rule_lines(text: &str, lang: &str) -> Vec<(String, String)> {
    if text.trim().to_uppercase().starts_with("NONE") {
        return Vec::new();
    }
    text.lines()
        .filter_map(|l| {
            let t = l.trim().trim_start_matches("- ").trim();
            let (section, rule) = match t.strip_prefix("[LANG]") {
                Some(r) => (lang.to_string(), r),
                None => ("general".to_string(), t.strip_prefix("[GENERAL]")?),
            };
            let rule = rule.trim().trim_matches('"').trim().to_string();
            valid_rule(&rule).then_some((section, rule))
        })
        .take(2)
        .collect()
}

fn existing_rules_text(lang: &str) -> String {
    let lines: Vec<String> = all_rules()
        .into_iter()
        .filter(|s| s.section == "general" || s.section == lang)
        .flat_map(|s| s.rules.into_iter().map(move |r| format!("- [{}] {r}", s.section)))
        .collect();
    if lines.is_empty() {
        "(none yet)".into()
    } else {
        crate::tools::truncate(&lines.join("\n"), 1500)
    }
}

fn describe_event(e: &FeedbackEvent) -> String {
    let mut s = String::new();
    if !e.before.is_empty() {
        s.push_str(&format!("--- code before ---\n{}\n", e.before));
    }
    if !e.proposed.is_empty() {
        s.push_str(&format!("--- assistant's version ---\n{}\n", e.proposed));
    }
    if !e.user_version.is_empty() {
        s.push_str(&format!("--- the user's version ---\n{}\n", e.user_version));
    }
    s
}

fn verb(kind: &str) -> &'static str {
    match kind {
        "rejected" => "rejected this change",
        "rewritten" => "accepted the change but then rewrote it",
        "reverted" => "reverted this change",
        _ => "commented on the assistant's code",
    }
}

/// Asks the model for a reusable rule behind one piece of feedback. Returns (section, rule)s.
pub async fn distill(e: &FeedbackEvent, model: &str) -> Vec<(String, String)> {
    let prompt = format!(
        "You keep a short list of coding rules for a user, learned from their feedback on code an AI assistant wrote.\n\n\
         Language: {lang}\nFile: {file}\n{change}\
         The user {verb}. Their words: \"{reason}\"\n\n\
         Existing rules:\n{rules}\n\n\
         If the feedback shows a preference that should apply to FUTURE code (style, naming, libraries, structure, error handling, safety, comments), \
         write it as ONE imperative rule under 25 words, e.g. \"Use pathlib instead of os.path for file paths.\" \
         Start the line with [LANG] if it is about {lang} specifically, or [GENERAL] if it applies to any language.\n\
         If it only concerns this one change (a one-off bug, wrong logic for this task, a typo) or an existing rule already covers it, output exactly NONE.",
        lang = e.lang,
        file = e.file,
        change = describe_event(e),
        verb = verb(&e.kind),
        reason = e.reason.replace('"', "'"),
        rules = existing_rules_text(&e.lang),
    );
    match generate(&prompt, model).await {
        Some(text) => parse_rule_lines(&text, &e.lang),
        None => Vec::new(),
    }
}

async fn learn_from_reason(app: &AppHandle, e: &FeedbackEvent, model: &str) {
    for (section, rule) in distill(e, model).await {
        if let Ok(true) = add_rule(&section, &rule) {
            emit_learned(app, &section, &rule);
        }
    }
    mark_processed(|ev| ev.at == e.at && ev.kind == e.kind && ev.proposed == e.proposed);
}

fn mark_processed(pred: impl Fn(&FeedbackEvent) -> bool) {
    let _g = lock();
    let mut events = read_events();
    let mut changed = false;
    for ev in events.iter_mut().filter(|ev| !ev.processed && pred(ev)) {
        ev.processed = true;
        changed = true;
    }
    if changed {
        let _ = write_events(&events);
    }
}

/// Looks for one consistent preference behind several reasonless rejections or rewrites.
async fn mine_patterns(app: &AppHandle, lang: &str, model: &str) {
    let pending: Vec<FeedbackEvent> = read_events()
        .into_iter()
        .filter(|e| {
            !e.processed && e.lang == lang && e.reason.is_empty() && matches!(e.kind.as_str(), "rejected" | "rewritten" | "reverted")
        })
        .collect();
    if pending.len() < MINE_AFTER {
        return;
    }
    let batch: Vec<&FeedbackEvent> = pending.iter().rev().take(8).collect();
    let cases: String = batch
        .iter()
        .enumerate()
        .map(|(i, e)| {
            format!(
                "Case {} ({}):\n{}",
                i + 1,
                verb(&e.kind),
                crate::tools::truncate(&describe_event(e), 900)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let prompt = format!(
        "An AI assistant wrote code for a user. The user rejected, reverted or rewrote these {lang} changes without saying why:\n\n{cases}\n\
         Existing rules:\n{rules}\n\n\
         Is there ONE consistent preference behind at least two of these cases that should apply to future code? \
         If yes, output it as one imperative rule under 25 words, starting with [LANG] if it is about {lang} specifically or [GENERAL] otherwise. \
         If there is no clear shared preference, or an existing rule covers it, output exactly NONE.",
        rules = existing_rules_text(lang),
    );
    if let Some(text) = generate(&prompt, model).await {
        for (section, rule) in parse_rule_lines(&text, lang) {
            if let Ok(true) = add_rule(&section, &rule) {
                emit_learned(app, &section, &rule);
            }
        }
    }
    let ids: Vec<(String, String)> = batch.iter().map(|e| (e.at.clone(), e.proposed.clone())).collect();
    mark_processed(|ev| ids.iter().any(|(at, p)| &ev.at == at && &ev.proposed == p));
}

/// Whether a message typed after a proposal reads like feedback on the code.
pub fn looks_like_feedback(msg: &str) -> bool {
    let m = format!(" {} ", msg.to_lowercase());
    const CUES: &[&str] = &[
        " don't ",
        " dont ",
        " do not ",
        " never ",
        " always ",
        " instead",
        " prefer",
        " should ",
        " shouldn't ",
        " wrong",
        " not like that",
        " too ",
        " why did you",
        " stop ",
        " avoid ",
        " keep the ",
        " keep it ",
        " rather ",
        " i said ",
        " no,",
        " no ",
        " revert",
        " undo",
        " broke ",
        " broken",
    ];
    msg.len() >= 8 && msg.len() <= 1500 && CUES.iter().any(|c| m.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_round_trip_by_section() {
        let content = "# Coding rules\n\n## general\n- Keep functions small\n\n## python\n- Use pathlib\n- Type-hint public functions\n";
        let s = parse_rules(content);
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].rules, vec!["Use pathlib", "Type-hint public functions"]);
        let rendered = render_rules(&s);
        assert_eq!(parse_rules(&rendered)[1].rules, s[1].rules);
        assert!(rendered.find("## general").unwrap() < rendered.find("## python").unwrap());
    }

    #[test]
    fn model_answers_are_parsed_conservatively() {
        assert!(parse_rule_lines("NONE", "python").is_empty());
        assert_eq!(
            parse_rule_lines("[LANG] Use pathlib instead of os.path.", "python"),
            vec![("python".to_string(), "Use pathlib instead of os.path.".to_string())]
        );
        assert_eq!(
            parse_rule_lines("- [GENERAL] Never swallow exceptions silently.", "rust")[0].0,
            "general"
        );
        assert!(parse_rule_lines("Sure! Here is a rule: be nice", "python").is_empty());
        assert!(parse_rule_lines("[LANG] x", "python").is_empty());
    }

    #[test]
    fn duplicates_and_feedback_cues() {
        assert!(near_duplicate("Use pathlib instead of os.path", "Use pathlib instead of os.path."));
        assert!(!near_duplicate("Use pathlib", "Prefer f-strings over format()"));
        assert!(looks_like_feedback("No, don't use global variables here"));
        assert!(looks_like_feedback("I'd prefer a dict instead"));
        assert!(!looks_like_feedback("Now add a CLI flag for the output path"));
    }

    /// `TOBYBOT_TEST_MODEL=phi4-mini cargo test --lib feedback::tests::live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_feedback_becomes_a_reusable_rule() {
        let model = std::env::var("TOBYBOT_TEST_MODEL").unwrap_or_else(|_| "phi4-mini".into());
        let reusable = FeedbackEvent {
            lang: "python".into(),
            kind: "rejected".into(),
            file: "tools.py".into(),
            before: "    path = os.path.join(base, name)".into(),
            proposed: "    path = os.path.join(base, name)\n    if not os.path.exists(path):\n        return None".into(),
            reason: "Stop using os.path everywhere, I always want pathlib in my scripts".into(),
            ..Default::default()
        };
        let rules = distill(&reusable, &model).await;
        println!("reusable -> {rules:?}");
        assert!(rules.iter().any(|(_, r)| r.to_lowercase().contains("pathlib")), "{rules:?}");

        let one_off = FeedbackEvent {
            lang: "python".into(),
            kind: "rejected".into(),
            file: "tools.py".into(),
            before: "    total = price * qty".into(),
            proposed: "    total = price * qty * 1.2".into(),
            reason: "No, VAT is already included in price for this report".into(),
            ..Default::default()
        };
        println!("one-off -> {:?}", distill(&one_off, &model).await);
    }

    #[test]
    fn changed_region_finds_the_edit() {
        let (old, new) = changed_region("a\nb\nc\nd\n", "a\nb\nX\nd\n");
        assert_eq!(old, "b\nc\nd\n");
        assert_eq!(new, "b\nX\nd\n");
    }
}

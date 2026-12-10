//! Code intelligence shared by the edit tools and the Code view: language detection,
//! tree-sitter outlines and syntax checks, and the edit engine.
//!
//! The edit engine changes only the text each edit names. It never rewrites a whole file, and it
//! refuses edits it cannot place unambiguously, edits outside the allowed line range, and
//! edits that delete far more than they add (the usual way a model "loses" half a script).

use serde::Serialize;
use serde_json::Value;
use std::path::Path;

// --- languages ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Python,
    Rust,
    JavaScript,
    TypeScript,
    Tsx,
    Bash,
    Go,
    C,
    Cpp,
    Java,
    Json,
    Css,
    Html,
}

impl Lang {
    pub fn from_ext(ext: &str) -> Option<Lang> {
        Some(match ext.to_lowercase().as_str() {
            "py" | "pyw" | "pyi" => Lang::Python,
            "rs" => Lang::Rust,
            "js" | "mjs" | "cjs" | "jsx" => Lang::JavaScript,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "sh" | "bash" | "zsh" => Lang::Bash,
            "go" => Lang::Go,
            "c" | "h" => Lang::C,
            "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => Lang::Cpp,
            "java" => Lang::Java,
            "json" => Lang::Json,
            "css" => Lang::Css,
            "html" | "htm" => Lang::Html,
            _ => return None,
        })
    }

    pub fn from_path(path: &Path) -> Option<Lang> {
        let name = path.file_name()?.to_str()?.to_lowercase();
        if matches!(name.as_str(), ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | "pkgbuild") {
            return Some(Lang::Bash);
        }
        Self::from_ext(path.extension()?.to_str()?)
    }

    /// Accepts the Monaco language ids this module produces, plus common aliases.
    pub fn from_id(id: &str) -> Option<Lang> {
        Some(match id.to_lowercase().as_str() {
            "python" | "py" => Lang::Python,
            "rust" | "rs" => Lang::Rust,
            "javascript" | "js" => Lang::JavaScript,
            "typescript" | "ts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "shell" | "bash" | "sh" => Lang::Bash,
            "go" => Lang::Go,
            "c" => Lang::C,
            "cpp" | "c++" => Lang::Cpp,
            "java" => Lang::Java,
            "json" => Lang::Json,
            "css" => Lang::Css,
            "html" => Lang::Html,
            _ => return None,
        })
    }

    /// File name first, then the language id, then a shebang line.
    pub fn detect(name: Option<&str>, id: Option<&str>, content: &str) -> Option<Lang> {
        if let Some(l) = name.and_then(|n| Lang::from_path(Path::new(n))) {
            return Some(l);
        }
        if let Some(l) = id.and_then(Lang::from_id) {
            return Some(l);
        }
        let first = content.lines().next().unwrap_or("");
        if first.starts_with("#!") {
            if first.contains("python") {
                return Some(Lang::Python);
            }
            if first.contains("node") {
                return Some(Lang::JavaScript);
            }
            if first.contains("sh") {
                return Some(Lang::Bash);
            }
        }
        None
    }

    /// Monaco language id.
    pub fn id(self) -> &'static str {
        match self {
            Lang::Python => "python",
            Lang::Rust => "rust",
            Lang::JavaScript => "javascript",
            Lang::TypeScript | Lang::Tsx => "typescript",
            Lang::Bash => "shell",
            Lang::Go => "go",
            Lang::C => "c",
            Lang::Cpp => "cpp",
            Lang::Java => "java",
            Lang::Json => "json",
            Lang::Css => "css",
            Lang::Html => "html",
        }
    }

    /// Section name for learned coding rules (TSX shares TypeScript's rules).
    pub fn rules_key(self) -> &'static str {
        match self {
            Lang::Bash => "bash",
            Lang::Tsx => "typescript",
            other => other.id(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Lang::Python => "Python",
            Lang::Rust => "Rust",
            Lang::JavaScript => "JavaScript",
            Lang::TypeScript => "TypeScript",
            Lang::Tsx => "TSX",
            Lang::Bash => "Bash",
            Lang::Go => "Go",
            Lang::C => "C",
            Lang::Cpp => "C++",
            Lang::Java => "Java",
            Lang::Json => "JSON",
            Lang::Css => "CSS",
            Lang::Html => "HTML",
        }
    }

    fn grammar(self) -> tree_sitter::Language {
        match self {
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Bash => tree_sitter_bash::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::C => tree_sitter_c::LANGUAGE.into(),
            Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Lang::Java => tree_sitter_java::LANGUAGE.into(),
            Lang::Json => tree_sitter_json::LANGUAGE.into(),
            Lang::Css => tree_sitter_css::LANGUAGE.into(),
            Lang::Html => tree_sitter_html::LANGUAGE.into(),
        }
    }

    fn parse(self, src: &str) -> Option<tree_sitter::Tree> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&self.grammar()).ok()?;
        parser.parse(src, None)
    }
}

// --- outline -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Symbol {
    pub kind: &'static str,
    pub name: String,
    /// 1-based, inclusive.
    pub start_line: usize,
    pub end_line: usize,
    pub depth: usize,
}

fn symbol_kind(lang: Lang, node: &tree_sitter::Node) -> Option<&'static str> {
    let k = node.kind();
    Some(match lang {
        Lang::Python => match k {
            "function_definition" => "function",
            "class_definition" => "class",
            _ => return None,
        },
        Lang::Rust => match k {
            "function_item" | "function_signature_item" => "fn",
            "struct_item" => "struct",
            "enum_item" => "enum",
            "union_item" => "union",
            "trait_item" => "trait",
            "impl_item" => "impl",
            "mod_item" if node.child_by_field_name("body").is_some() => "mod",
            "macro_definition" => "macro",
            "const_item" => "const",
            "static_item" => "static",
            "type_item" => "type",
            _ => return None,
        },
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => match k {
            "function_declaration" | "generator_function_declaration" => "function",
            "class_declaration" | "abstract_class_declaration" => "class",
            "method_definition" | "abstract_method_signature" => "method",
            "interface_declaration" => "interface",
            "type_alias_declaration" => "type",
            "enum_declaration" => "enum",
            "internal_module" | "module" => "namespace",
            "variable_declarator" => {
                let value = node.child_by_field_name("value")?;
                if matches!(
                    value.kind(),
                    "arrow_function" | "function_expression" | "function" | "generator_function"
                ) {
                    "function"
                } else {
                    return None;
                }
            }
            _ => return None,
        },
        Lang::Bash => match k {
            "function_definition" => "function",
            _ => return None,
        },
        Lang::Go => match k {
            "function_declaration" => "func",
            "method_declaration" => "method",
            "type_spec" => "type",
            _ => return None,
        },
        Lang::C | Lang::Cpp => match k {
            "function_definition" => "function",
            "struct_specifier" if node.child_by_field_name("body").is_some() => "struct",
            "class_specifier" if node.child_by_field_name("body").is_some() => "class",
            "union_specifier" if node.child_by_field_name("body").is_some() => "union",
            "enum_specifier" if node.child_by_field_name("body").is_some() => "enum",
            "namespace_definition" => "namespace",
            _ => return None,
        },
        Lang::Java => match k {
            "class_declaration" => "class",
            "interface_declaration" => "interface",
            "enum_declaration" => "enum",
            "record_declaration" => "record",
            "annotation_type_declaration" => "annotation",
            "method_declaration" => "method",
            "constructor_declaration" => "constructor",
            _ => return None,
        },
        Lang::Json => match k {
            "pair" => "key",
            _ => return None,
        },
        Lang::Css => match k {
            "rule_set" => "rule",
            "media_statement" => "@media",
            "keyframes_statement" => "@keyframes",
            _ => return None,
        },
        Lang::Html => match k {
            "script_element" => "script",
            "style_element" => "style",
            _ => return None,
        },
    })
}

fn node_text<'a>(node: &tree_sitter::Node, src: &'a str) -> &'a str {
    node.utf8_text(src.as_bytes()).unwrap_or("")
}

fn one_line(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::tools::truncate(&s, max)
}

/// The name in a C/C++ declarator chain (`*foo(int)`, `Klass::method()`...).
fn declarator_name(node: tree_sitter::Node, src: &str) -> Option<String> {
    let mut cur = node;
    for _ in 0..8 {
        match cur.kind() {
            "identifier" | "field_identifier" | "qualified_identifier" | "destructor_name" | "operator_name" | "type_identifier" => {
                return Some(node_text(&cur, src).to_string());
            }
            _ => cur = cur.child_by_field_name("declarator")?,
        }
    }
    None
}

fn symbol_name(lang: Lang, node: &tree_sitter::Node, src: &str) -> String {
    let field = |f: &str| node.child_by_field_name(f).map(|n| node_text(&n, src).to_string());
    let name = match node.kind() {
        "impl_item" => {
            let ty = field("type").unwrap_or_default();
            match field("trait") {
                Some(tr) => Some(format!("{tr} for {ty}")),
                None => Some(ty),
            }
        }
        "function_definition" if matches!(lang, Lang::C | Lang::Cpp) => {
            node.child_by_field_name("declarator").and_then(|d| declarator_name(d, src))
        }
        "pair" => field("key").map(|k| k.trim_matches('"').to_string()),
        "rule_set" => Some(node_text(node, src).split('{').next().unwrap_or("").to_string()),
        "media_statement" | "keyframes_statement" => Some(node_text(node, src).split('{').next().unwrap_or("").to_string()),
        "script_element" => Some("<script>".into()),
        "style_element" => Some("<style>".into()),
        _ => field("name"),
    };
    one_line(&name.unwrap_or_else(|| "(anonymous)".into()), 80)
}

/// Definitions (functions, classes, methods...) with their line ranges, outermost first.
pub fn outline(lang: Lang, src: &str) -> Vec<Symbol> {
    let Some(tree) = lang.parse(src) else { return Vec::new() };
    let mut out = Vec::new();
    // (node, depth of enclosing symbols, kind of the closest enclosing symbol)
    let mut stack: Vec<(tree_sitter::Node, usize, Option<&'static str>)> = vec![(tree.root_node(), 0, None)];
    while let Some((node, depth, parent_kind)) = stack.pop() {
        let mut child_depth = depth;
        let mut child_parent = parent_kind;
        // JSON: only the top two levels of keys, or big files drown in them.
        let json_too_deep = lang == Lang::Json && depth >= 2;
        if let Some(mut kind) = symbol_kind(lang, &node).filter(|_| !json_too_deep) {
            if matches!(kind, "function" | "fn") && matches!(parent_kind, Some("class" | "impl" | "trait" | "interface")) {
                kind = "method";
            }
            // Decorators belong to the definition they decorate.
            let start = match node.parent() {
                Some(p) if p.kind() == "decorated_definition" => p.start_position().row,
                _ => node.start_position().row,
            };
            out.push(Symbol {
                kind,
                name: symbol_name(lang, &node, src),
                start_line: start + 1,
                end_line: node.end_position().row + 1,
                depth,
            });
            child_depth = depth + 1;
            child_parent = Some(kind);
        }
        // Children in reverse so they pop in source order.
        let mut cursor = node.walk();
        let children: Vec<_> = node.named_children(&mut cursor).collect();
        for c in children.into_iter().rev() {
            stack.push((c, child_depth, child_parent));
        }
    }
    out
}

pub fn format_outline(symbols: &[Symbol], max_lines: usize) -> String {
    let mut lines: Vec<String> = symbols
        .iter()
        .map(|s| {
            format!(
                "{}{} {}  (lines {}-{})",
                "  ".repeat(s.depth),
                s.kind,
                s.name,
                s.start_line,
                s.end_line
            )
        })
        .collect();
    if lines.len() > max_lines {
        let extra = lines.len() - max_lines;
        lines.truncate(max_lines);
        lines.push(format!("… {extra} more definitions"));
    }
    lines.join("\n")
}

/// Symbols whose name matches `query` (exact, `Outer.inner`, then case-insensitive substring).
pub fn find_symbols<'a>(symbols: &'a [Symbol], query: &str) -> Vec<&'a Symbol> {
    let q = query.trim().trim_end_matches("()");
    let last = q.rsplit(['.', ':']).next().unwrap_or(q);
    let exact: Vec<&Symbol> = symbols.iter().filter(|s| s.name == q || s.name == last).collect();
    if !exact.is_empty() {
        // `Outer.inner`: prefer the one nested in a matching parent.
        if last != q {
            let outer = q.split(['.', ':']).find(|p| !p.is_empty()).unwrap_or("");
            let nested: Vec<&Symbol> = exact
                .iter()
                .copied()
                .filter(|s| {
                    symbols
                        .iter()
                        .any(|p| p.name.contains(outer) && p.start_line <= s.start_line && p.end_line >= s.end_line && p.depth < s.depth)
                })
                .collect();
            if !nested.is_empty() {
                return nested;
            }
        }
        return exact;
    }
    let lower = last.to_lowercase();
    symbols.iter().filter(|s| s.name.to_lowercase().contains(&lower)).collect()
}

// --- syntax checks -----------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct SyntaxIssue {
    /// 1-based line and column.
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub message: String,
}

/// Syntax errors tree-sitter finds (at most 50).
pub fn syntax_issues(lang: Lang, src: &str) -> Vec<SyntaxIssue> {
    let Some(tree) = lang.parse(src) else { return Vec::new() };
    let root = tree.root_node();
    if !root.has_error() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if out.len() >= 50 {
            break;
        }
        if node.is_missing() || node.is_error() {
            let (s, e) = (node.start_position(), node.end_position());
            let message = if node.is_missing() {
                format!("Missing `{}`", node.kind())
            } else {
                let snippet = one_line(node_text(&node, src).lines().next().unwrap_or(""), 40);
                if snippet.is_empty() {
                    "Syntax error".to_string()
                } else {
                    format!("Syntax error near `{snippet}`")
                }
            };
            out.push(SyntaxIssue {
                line: s.row + 1,
                column: s.column + 1,
                end_line: e.row + 1,
                end_column: e.column + 1,
                message,
            });
            continue;
        }
        if node.has_error() {
            let mut cursor = node.walk();
            let children: Vec<_> = node.children(&mut cursor).collect();
            stack.extend(children.into_iter().rev());
        }
    }
    out.sort_by_key(|i| (i.line, i.column));
    out
}

/// Runs a checker with `input` on stdin. Returns its combined output on failure, None on
/// success or when the checker could not run.
fn run_checker(program: &str, args: &[&str], input: &str) -> Option<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .env("PATH", crate::dispatch::build_path_env())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let input = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > std::time::Duration::from_secs(10) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(15)),
            Err(_) => return None,
        }
    }
    let _ = writer.join();
    let out = child.wait_with_output().ok()?;
    if out.status.success() {
        return None;
    }
    let text = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    Some(crate::tools::truncate_middle(text.trim(), 1200))
}

/// The language's own compiler/parser, for errors tree-sitter accepts (e.g. Python's
/// `return` outside a function). Returns the error text, or None if it passes or no checker exists.
pub fn compiler_check(lang: Lang, src: &str) -> Option<String> {
    match lang {
        Lang::Python => run_checker("python3", &["-c", "import sys\ncompile(sys.stdin.read(), '<file>', 'exec')"], src).map(|e| {
            e.lines()
                .rev()
                .take(4)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n")
        }),
        Lang::Bash => run_checker("bash", &["-n"], src),
        Lang::Json => serde_json::from_str::<Value>(src).err().map(|e| format!("Invalid JSON: {e}")),
        Lang::JavaScript => {
            let path = std::path::PathBuf::from(format!("/dev/shm/tobybot-check-{}.mjs", crate::uuid_simple()));
            std::fs::write(&path, src).ok()?;
            let res = run_checker("node", &["--check", &path.to_string_lossy()], "");
            let _ = std::fs::remove_file(&path);
            res.map(|e| e.replace(&path.to_string_lossy().to_string(), "<file>"))
        }
        _ => None,
    }
}

/// Explains what an edit broke, comparing syntax before and after. None when the change
/// introduces no new syntax errors (an already-broken file may stay as broken as it was).
pub fn syntax_regression(lang: Lang, before: &str, after: &str) -> Option<String> {
    let (b, a) = (syntax_issues(lang, before), syntax_issues(lang, after));
    if a.len() > b.len() {
        let list: Vec<String> = a.iter().take(5).map(|i| format!("line {}: {}", i.line, i.message)).collect();
        return Some(format!("The result has syntax errors: {}", list.join("; ")));
    }
    if a.is_empty() {
        if let Some(err) = compiler_check(lang, after) {
            if compiler_check(lang, before).is_none() {
                return Some(format!("The result no longer compiles:\n{err}"));
            }
        }
    }
    None
}

// --- edits -------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditSpec {
    /// The exact current text to replace.
    pub old_text: Option<String>,
    pub new_text: String,
    /// Line range to replace (1-based, inclusive) when no old_text is given; with old_text,
    /// a hint that picks between several matches.
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    /// Insert new_text after this line (0 = top of file).
    pub insert_after_line: Option<usize>,
}

fn val_str(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| v.get(*k).and_then(|x| x.as_str()).map(String::from))
}

fn val_usize(v: &Value, keys: &[&str]) -> Option<usize> {
    keys.iter().find_map(|k| {
        v.get(*k).and_then(|x| {
            x.as_u64()
                .map(|n| n as usize)
                .or_else(|| x.as_str().and_then(|s| s.trim().parse().ok()))
        })
    })
}

impl EditSpec {
    /// Tolerant of the argument names small models tend to invent.
    pub fn from_value(v: &Value) -> EditSpec {
        EditSpec {
            old_text: val_str(v, &["old_text", "old_string", "old", "find", "search"]).filter(|s| !s.is_empty()),
            new_text: val_str(v, &["new_text", "new_string", "new", "replace", "replacement"]).unwrap_or_default(),
            start_line: val_usize(v, &["start_line", "line", "from_line"]),
            end_line: val_usize(v, &["end_line", "to_line"]),
            insert_after_line: val_usize(v, &["insert_after_line", "insert_after"]),
        }
    }
}

/// The `edits` array (also accepted as a JSON string), or one edit given at the top level.
pub fn parse_edits(args: &Value) -> Result<Vec<EditSpec>, String> {
    let list = match args.get("edits") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Array(a)) => a,
            Ok(v @ Value::Object(_)) => vec![v],
            _ => return Err("`edits` must be a list of {old_text, new_text} objects".into()),
        },
        Some(v @ Value::Object(_)) => vec![v.clone()],
        _ => vec![args.clone()],
    };
    let edits: Vec<EditSpec> = list.iter().map(EditSpec::from_value).collect();
    if edits.is_empty() {
        return Err("No edits given".into());
    }
    Ok(edits)
}

#[derive(Debug, Clone, Serialize)]
pub struct Hunk {
    /// 1-based position of the edit in the request.
    pub index: usize,
    /// Lines replaced in the original (1-based, inclusive). For a pure insertion,
    /// `end_line == start_line - 1`.
    pub start_line: usize,
    pub end_line: usize,
    /// Where the new text sits in the result.
    pub new_start_line: usize,
    pub new_end_line: usize,
    pub old_text: String,
    pub new_text: String,
    /// "exact", "whitespace-tolerant", "line range" or "insert".
    pub matched: &'static str,
    #[serde(skip)]
    start: usize,
    #[serde(skip)]
    end: usize,
}

#[derive(Debug, Clone)]
pub struct EditOutcome {
    pub content: String,
    pub hunks: Vec<Hunk>,
}

#[derive(Debug, Clone, Default)]
pub struct EditOptions {
    /// Only lines in this range (1-based, inclusive) may change.
    pub scope: Option<(usize, usize)>,
    pub allow_large_deletion: bool,
}

/// Byte offsets of each line start.
struct LineIndex {
    starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    fn new(src: &str) -> Self {
        let mut starts = vec![0];
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' && i + 1 < src.len() {
                starts.push(i + 1);
            }
        }
        if src.is_empty() {
            starts.clear();
        }
        LineIndex { starts, len: src.len() }
    }
    fn count(&self) -> usize {
        self.starts.len()
    }
    /// 0-based line containing byte `pos`.
    fn line_of(&self, pos: usize) -> usize {
        match self.starts.binary_search(&pos) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }
    fn start(&self, line: usize) -> usize {
        self.starts.get(line).copied().unwrap_or(self.len)
    }
    /// End of `line`, newline included.
    fn end_incl(&self, line: usize) -> usize {
        self.starts.get(line + 1).copied().unwrap_or(self.len)
    }
    /// End of `line`, newline excluded.
    fn end_excl(&self, src: &str, line: usize) -> usize {
        let e = self.end_incl(line);
        if e > 0 && src.as_bytes().get(e - 1) == Some(&b'\n') {
            e - 1
        } else {
            e
        }
    }
}

fn normalize(s: &str) -> (String, bool) {
    if s.contains("\r\n") {
        (s.replace("\r\n", "\n"), true)
    } else {
        (s.to_string(), false)
    }
}

fn restore(s: String, crlf: bool) -> String {
    if crlf {
        s.replace('\n', "\r\n")
    } else {
        s
    }
}

/// Lines like `   12  code` copied from numbered tool output.
fn has_line_number_prefix(line: &str) -> bool {
    let t = line.trim_start();
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && t[digits..].starts_with("  ")
}

fn strip_line_numbers(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let numbered = lines.iter().filter(|l| !l.trim().is_empty()).all(|l| has_line_number_prefix(l));
    if !numbered || lines.iter().all(|l| l.trim().is_empty()) {
        return None;
    }
    Some(
        lines
            .iter()
            .map(|l| {
                if l.trim().is_empty() {
                    String::new()
                } else {
                    let t = l.trim_start();
                    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
                    t[digits + 2..].to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

pub fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn leading_ws(s: &str) -> &str {
    &s[..s.len() - s.trim_start().len()]
}

fn trim_blank_edges(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.iter().position(|l| !l.trim().is_empty());
    let last = lines.iter().rposition(|l| !l.trim().is_empty());
    match (first, last) {
        (Some(f), Some(l)) => lines[f..=l].to_vec(),
        _ => Vec::new(),
    }
}

/// Re-indents `new` by the difference between the indentation the model used and the file's.
pub fn reindent(new: &str, model_indent: &str, file_indent: &str) -> String {
    if model_indent == file_indent {
        return new.to_string();
    }
    new.lines()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else if let Some(rest) = l.strip_prefix(model_indent) {
                format!("{file_indent}{rest}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn nearest(positions: &[usize], idx: &LineIndex, hint_line: usize) -> usize {
    *positions
        .iter()
        .min_by_key(|p| (idx.line_of(**p) + 1).abs_diff(hint_line))
        .expect("positions is non-empty")
}

fn numbered(src_lines: &[&str], from: usize, to: usize) -> String {
    (from..=to.min(src_lines.len()))
        .map(|n| format!("{n:>5}  {}", src_lines.get(n - 1).copied().unwrap_or("")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The window of the file most similar to `old` (for an error message), or None.
pub fn closest_window(file_lines: &[&str], old: &[&str]) -> Option<(usize, f32)> {
    let n = old.len();
    if n == 0 || file_lines.len() < n {
        return None;
    }
    let keys: Vec<String> = file_lines.iter().map(|l| squash(l)).collect();
    let old_keys: Vec<String> = old.iter().map(|l| squash(l)).collect();
    // Candidate starts: lines equal to some old line (shifted to where that window would start),
    // plus the best fuzzy matches of the first line.
    let mut candidates: Vec<usize> = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        if k.is_empty() {
            continue;
        }
        for (j, ok) in old_keys.iter().enumerate() {
            if !ok.is_empty() && k == ok && i >= j && i - j + n <= keys.len() {
                candidates.push(i - j);
            }
        }
    }
    if !old_keys[0].is_empty() {
        let mut firsts: Vec<(f32, usize)> = keys
            .iter()
            .enumerate()
            .filter(|(i, k)| !k.is_empty() && i + n <= keys.len())
            .map(|(i, k)| (similar::TextDiff::from_chars(k.as_str(), old_keys[0].as_str()).ratio(), i))
            .collect();
        firsts.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        candidates.extend(firsts.iter().take(5).map(|(_, i)| *i));
    }
    candidates.sort_unstable();
    candidates.dedup();
    let old_joined = old_keys.join("\n");
    candidates
        .into_iter()
        .take(200)
        .map(|s| {
            (
                s,
                similar::TextDiff::from_chars(keys[s..s + n].join("\n").as_str(), old_joined.as_str()).ratio(),
            )
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
}

/// Finds where edit `k` applies. Returns (start, end, replacement, how).
fn locate(src: &str, idx: &LineIndex, k: usize, e: &EditSpec) -> Result<(usize, usize, String, &'static str), String> {
    let total = idx.count();
    let src_lines: Vec<&str> = src.lines().collect();

    if let Some(after) = e.insert_after_line.filter(|_| e.old_text.is_none()) {
        if after > total {
            return Err(format!(
                "Edit {k}: insert_after_line {after} is past the end of the file ({total} lines)."
            ));
        }
        if e.new_text.is_empty() {
            return Err(format!("Edit {k}: nothing to insert (new_text is empty)."));
        }
        let pos = if after == 0 { 0 } else { idx.end_incl(after - 1) };
        let mut text = e.new_text.clone();
        if pos == src.len() && !src.is_empty() && !src.ends_with('\n') {
            text = format!("\n{}", text.trim_end_matches('\n'));
        } else if !text.ends_with('\n') {
            text.push('\n');
        }
        return Ok((pos, pos, text, "insert"));
    }

    let Some(old) = e.old_text.as_deref() else {
        let Some(s) = e.start_line else {
            return Err(format!(
                "Edit {k} needs old_text (the exact current text to replace), or start_line and end_line, or insert_after_line."
            ));
        };
        let end = e.end_line.unwrap_or(s);
        if s == 0 || end < s || end > total {
            return Err(format!("Edit {k}: line range {s}-{end} is not inside the file (1-{total})."));
        }
        if e.new_text.is_empty() {
            // Delete the lines, newline included (or the newline before them at the end of the file).
            let (mut from, to) = (idx.start(s - 1), idx.end_incl(end - 1));
            if to == src.len() && !src.ends_with('\n') && from > 0 {
                from -= 1;
            }
            return Ok((from, to, String::new(), "line range"));
        }
        let text = e.new_text.strip_suffix('\n').unwrap_or(&e.new_text).to_string();
        return Ok((idx.start(s - 1), idx.end_excl(src, end - 1), text, "line range"));
    };

    if old == e.new_text {
        return Err(format!("Edit {k}: old_text and new_text are identical, so it changes nothing."));
    }

    // 1. Exact.
    let positions: Vec<usize> = src.match_indices(old).map(|(p, _)| p).collect();
    if !positions.is_empty() {
        let pos = match (positions.len(), e.start_line) {
            (1, _) => positions[0],
            (_, Some(hint)) => nearest(&positions, idx, hint),
            (n, None) => {
                let lines: Vec<String> = positions.iter().map(|p| (idx.line_of(*p) + 1).to_string()).collect();
                return Err(format!(
                    "Edit {k}: old_text appears {n} times (lines {}). Include more surrounding lines so it is unique, or add start_line to pick one.",
                    lines.join(", ")
                ));
            }
        };
        let mut end = pos + old.len();
        // Deleting whole lines also removes their line break.
        let whole_lines = (pos == 0 || src.as_bytes()[pos - 1] == b'\n') && (end == src.len() || src.as_bytes()[end] == b'\n');
        if e.new_text.is_empty() && whole_lines && end < src.len() {
            end += 1;
        }
        return Ok((pos, end, e.new_text.clone(), "exact"));
    }

    // 2. Copied from numbered output.
    if let Some(stripped) = strip_line_numbers(old) {
        let new = strip_line_numbers(&e.new_text).unwrap_or_else(|| e.new_text.clone());
        let retry = EditSpec {
            old_text: Some(stripped),
            new_text: new,
            ..e.clone()
        };
        return locate(src, idx, k, &retry);
    }

    // 3. Same lines, different indentation or spacing.
    let old_lines = trim_blank_edges(old);
    let n = old_lines.len();
    if n == 0 {
        return Err(format!("Edit {k}: old_text is blank."));
    }
    let old_keys: Vec<String> = old_lines.iter().map(|l| squash(l)).collect();
    let file_keys: Vec<String> = src_lines.iter().map(|l| squash(l)).collect();
    let starts: Vec<usize> = (0..file_keys.len().saturating_sub(n - 1))
        .filter(|&i| (0..n).all(|j| file_keys[i + j] == old_keys[j]))
        .collect();
    if !starts.is_empty() {
        let first = match (starts.len(), e.start_line) {
            (1, _) => starts[0],
            (_, Some(hint)) => *starts.iter().min_by_key(|s| (*s + 1).abs_diff(hint)).expect("non-empty"),
            (c, None) => {
                let lines: Vec<String> = starts.iter().map(|s| (s + 1).to_string()).collect();
                return Err(format!(
                    "Edit {k}: old_text matches {c} places (lines {}). Add start_line to pick one.",
                    lines.join(", ")
                ));
            }
        };
        let first_old = old_lines.iter().find(|l| !l.trim().is_empty()).copied().unwrap_or("");
        let first_file = src_lines[first + old_lines.iter().position(|l| !l.trim().is_empty()).unwrap_or(0)];
        let new_core = trim_blank_edges(&e.new_text).join("\n");
        let replacement = reindent(&new_core, leading_ws(first_old), leading_ws(first_file));
        let (from, to) = (idx.start(first), idx.end_excl(src, first + n - 1));
        if replacement.is_empty() {
            let to = idx.end_incl(first + n - 1);
            return Ok((from, to, String::new(), "whitespace-tolerant"));
        }
        return Ok((from, to, replacement, "whitespace-tolerant"));
    }

    // 4. Not found: point at the closest text.
    match closest_window(&src_lines, &old_lines) {
        Some((s, ratio)) if ratio >= 0.4 => Err(format!(
            "Edit {k}: old_text was not found. The closest text is lines {}-{} ({:.0}% similar):\n{}\nCopy the exact current text (without the line numbers), or use start_line/end_line.",
            s + 1,
            s + n,
            ratio * 100.0,
            numbered(&src_lines, s + 1, s + n)
        )),
        _ => Err(format!("Edit {k}: old_text was not found anywhere in the file. Read the file again and copy the exact text you want to change.")),
    }
}

fn line_count(s: &str) -> usize {
    if s.is_empty() {
        0
    } else {
        s.lines().count()
    }
}

fn assemble(src: &str, hunks: &[&Hunk]) -> String {
    let mut out = String::with_capacity(src.len() + 256);
    let mut cursor = 0;
    for h in hunks {
        out.push_str(&src[cursor..h.start]);
        out.push_str(&h.new_text);
        cursor = h.end;
    }
    out.push_str(&src[cursor..]);
    out
}

/// Applies `edits` to `original`, all or nothing.
pub fn apply_edits(original: &str, edits: &[EditSpec], opts: &EditOptions) -> Result<EditOutcome, String> {
    let (src, crlf) = normalize(original);
    let idx = LineIndex::new(&src);
    let mut hunks = Vec::with_capacity(edits.len());
    for (i, e) in edits.iter().enumerate() {
        let k = i + 1;
        let e = EditSpec {
            old_text: e.old_text.as_ref().map(|t| t.replace("\r\n", "\n")),
            new_text: e.new_text.replace("\r\n", "\n"),
            ..e.clone()
        };
        let (start, end, new_text, matched) = locate(&src, &idx, k, &e)?;
        let start_line = idx.line_of(start) + 1;
        let end_line = if end > start { idx.line_of(end - 1) + 1 } else { start_line - 1 };
        let start_line = if end == start && start == src.len() && !src.is_empty() {
            idx.count() + 1
        } else {
            start_line
        };
        let end_line = if end == start { start_line - 1 } else { end_line };

        if let Some((lo, hi)) = opts.scope {
            let inside = if end == start {
                start_line > lo.saturating_sub(1) && start_line <= hi + 1
            } else {
                start_line >= lo && end_line <= hi
            };
            if !inside {
                return Err(format!(
                    "Edit {k} changes lines {start_line}-{end_line}, but only lines {lo}-{hi} (the user's selection) may change. Keep every edit inside the selection."
                ));
            }
        }

        let old_text = src[start..end].to_string();
        let (removed, added) = (line_count(&old_text), line_count(&new_text));
        if !opts.allow_large_deletion && removed >= 12 && added * 3 < removed {
            return Err(format!(
                "Edit {k} would delete {removed} lines and add only {added}. Change only the lines that need fixing. If removing that code really is what the user asked for, retry with allow_large_deletion=true."
            ));
        }
        hunks.push(Hunk {
            index: k,
            start_line,
            end_line,
            new_start_line: 0,
            new_end_line: 0,
            old_text,
            new_text,
            matched,
            start,
            end,
        });
    }

    let mut order: Vec<usize> = (0..hunks.len()).collect();
    order.sort_by_key(|&i| (hunks[i].start, hunks[i].end, hunks[i].index));
    for w in order.windows(2) {
        let (a, b) = (&hunks[w[0]], &hunks[w[1]]);
        if a.end > b.start || (a.start == b.start && a.end > a.start && b.end > b.start) {
            return Err(format!(
                "Edits {} and {} change overlapping text. Combine them into one edit.",
                a.index, b.index
            ));
        }
    }

    // Where each hunk lands in the result.
    let mut line_delta: isize = 0;
    for &i in &order {
        let h = &mut hunks[i];
        let added = line_count(&h.new_text) as isize;
        let removed = if h.end > h.start {
            (h.end_line + 1 - h.start_line) as isize
        } else {
            0
        };
        h.new_start_line = (h.start_line as isize + line_delta).max(1) as usize;
        h.new_end_line = (h.new_start_line as isize + added - 1).max(h.new_start_line as isize - 1) as usize;
        line_delta += added - removed;
    }

    let sorted: Vec<&Hunk> = order.iter().map(|&i| &hunks[i]).collect();
    let content = assemble(&src, &sorted);
    let (before, after) = (line_count(&src), line_count(&content));
    if !opts.allow_large_deletion && before >= 30 && after * 10 < before * 6 {
        return Err(format!(
            "These edits would shrink the file from {before} to {after} lines. Change only what needs fixing. If that much removal really is intended, retry with allow_large_deletion=true."
        ));
    }
    Ok(EditOutcome {
        content: restore(content, crlf),
        hunks,
    })
}

/// Re-applies only the hunks whose index is in `keep` (used when the user accepts some changes).
pub fn apply_subset(original: &str, hunks: &[Hunk], keep: &[usize]) -> String {
    let (src, crlf) = normalize(original);
    let mut chosen: Vec<&Hunk> = hunks.iter().filter(|h| keep.contains(&h.index)).collect();
    chosen.sort_by_key(|h| (h.start, h.end, h.index));
    restore(assemble(&src, &chosen), crlf)
}

/// Unified diff for approval cards.
pub fn unified_diff(before: &str, after: &str, context: usize) -> String {
    similar::TextDiff::from_lines(before, after)
        .unified_diff()
        .context_radius(context)
        .header("before", "after")
        .to_string()
}

/// The changed regions of `content` with line numbers, so the model can check its own work.
pub fn describe_result(content: &str, hunks: &[Hunk], max_lines: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut sorted: Vec<&Hunk> = hunks.iter().collect();
    sorted.sort_by_key(|h| h.new_start_line);
    let mut out = Vec::new();
    let mut used = 0;
    for h in sorted {
        if used >= max_lines {
            out.push("…".to_string());
            break;
        }
        if h.new_end_line < h.new_start_line {
            out.push(format!("Edit {}: removed lines {}-{}.", h.index, h.start_line, h.end_line));
            continue;
        }
        let from = h.new_start_line.saturating_sub(1).max(1);
        let to = (h.new_end_line + 1).min(lines.len()).min(from + (max_lines - used).max(3));
        out.push(format!(
            "Edit {} (now lines {}-{}):\n{}",
            h.index,
            h.new_start_line,
            h.new_end_line,
            numbered(&lines, from, to)
        ));
        used += to + 1 - from;
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(old: &str, new: &str) -> EditSpec {
        EditSpec {
            old_text: Some(old.into()),
            new_text: new.into(),
            ..Default::default()
        }
    }

    const PY: &str = "import os\n\n\ndef load(path):\n    with open(path) as f:\n        return f.read()\n\n\nclass Store:\n    def get(self, key):\n        return self.data[key]\n\n    def put(self, key, value):\n        self.data[key] = value\n";

    #[test]
    fn exact_edits_apply_together() {
        let out = apply_edits(
            PY,
            &[
                edit("return f.read()", "return f.read().strip()"),
                edit("self.data[key] = value", "self.data[key] = value\n        self.dirty = True"),
            ],
            &EditOptions::default(),
        )
        .unwrap();
        assert!(out.content.contains("f.read().strip()"));
        assert!(out.content.contains("self.dirty = True"));
        assert_eq!(out.content.lines().count(), PY.lines().count() + 1);
        assert_eq!(out.hunks[1].start_line, 14);
    }

    #[test]
    fn indentation_differences_are_tolerated_and_fixed() {
        let out = apply_edits(
            PY,
            &[edit(
                "def get(self, key):\n    return self.data[key]",
                "def get(self, key):\n    return self.data.get(key)",
            )],
            &EditOptions::default(),
        )
        .unwrap();
        assert!(out.content.contains("    def get(self, key):\n        return self.data.get(key)\n"));
        assert_eq!(out.hunks[0].matched, "whitespace-tolerant");
    }

    #[test]
    fn numbered_copies_are_understood() {
        let out = apply_edits(
            PY,
            &[edit(
                "   11          return self.data[key]",
                "   11          return self.data.get(key)",
            )],
            &EditOptions::default(),
        )
        .unwrap();
        assert!(out.content.contains("        return self.data.get(key)\n"));
    }

    #[test]
    fn ambiguous_and_missing_text_is_refused_with_help() {
        let src = "a = 1\nb = 2\na = 1\n";
        let err = apply_edits(src, &[edit("a = 1", "a = 3")], &EditOptions::default()).unwrap_err();
        assert!(err.contains("2 times"), "{err}");
        let ok = apply_edits(
            src,
            &[EditSpec {
                start_line: Some(3),
                ..edit("a = 1", "a = 3")
            }],
            &EditOptions::default(),
        )
        .unwrap();
        assert_eq!(ok.content, "a = 1\nb = 2\na = 3\n");
        let err = apply_edits(PY, &[edit("return self.dta[ky]", "x")], &EditOptions::default()).unwrap_err();
        assert!(err.contains("closest text is lines 11-11"), "{err}");
    }

    #[test]
    fn large_deletions_and_overlaps_are_refused() {
        let big: String = (0..40).map(|i| format!("line {i}\n")).collect();
        let chunk: String = (5..25).map(|i| format!("line {i}\n")).collect();
        let err = apply_edits(&big, &[edit(&chunk, "")], &EditOptions::default()).unwrap_err();
        assert!(err.contains("would delete 20 lines"), "{err}");
        let ok = apply_edits(
            &big,
            &[edit(&chunk, "")],
            &EditOptions {
                allow_large_deletion: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ok.content.lines().count(), 20);
        let err = apply_edits(
            &big,
            &[edit("line 3\nline 4", "x"), edit("line 4\nline 5", "y")],
            &EditOptions::default(),
        )
        .unwrap_err();
        assert!(err.contains("overlapping"), "{err}");
    }

    #[test]
    fn selection_scope_is_enforced() {
        let opts = EditOptions {
            scope: Some((9, 11)),
            ..Default::default()
        };
        assert!(apply_edits(PY, &[edit("return self.data[key]", "return None")], &opts).is_ok());
        let err = apply_edits(PY, &[edit("import os", "import sys")], &opts).unwrap_err();
        assert!(err.contains("only lines 9-11"), "{err}");
    }

    #[test]
    fn line_ranges_inserts_and_deletes() {
        let src = "a\nb\nc\n";
        let out = apply_edits(
            src,
            &[EditSpec {
                start_line: Some(2),
                end_line: Some(2),
                new_text: "B".into(),
                ..Default::default()
            }],
            &EditOptions::default(),
        )
        .unwrap();
        assert_eq!(out.content, "a\nB\nc\n");
        let out = apply_edits(
            src,
            &[EditSpec {
                insert_after_line: Some(0),
                new_text: "top".into(),
                ..Default::default()
            }],
            &EditOptions::default(),
        )
        .unwrap();
        assert_eq!(out.content, "top\na\nb\nc\n");
        let out = apply_edits(
            src,
            &[EditSpec {
                insert_after_line: Some(3),
                new_text: "d".into(),
                ..Default::default()
            }],
            &EditOptions::default(),
        )
        .unwrap();
        assert_eq!(out.content, "a\nb\nc\nd\n");
        let out = apply_edits(src, &[edit("b", "")], &EditOptions::default()).unwrap();
        assert_eq!(out.content, "a\nc\n");
        let out = apply_edits("x\r\ny\r\n", &[edit("y", "z")], &EditOptions::default()).unwrap();
        assert_eq!(out.content, "x\r\nz\r\n");
    }

    #[test]
    fn subsets_keep_only_accepted_changes() {
        let out = apply_edits(
            PY,
            &[
                edit("import os", "import os\nimport sys"),
                edit("return f.read()", "return f.read().strip()"),
            ],
            &EditOptions::default(),
        )
        .unwrap();
        let only_second = apply_subset(PY, &out.hunks, &[2]);
        assert!(!only_second.contains("import sys"));
        assert!(only_second.contains("strip()"));
        assert_eq!(apply_subset(PY, &out.hunks, &[1, 2]), out.content);
    }

    #[test]
    fn outline_finds_definitions() {
        let syms = outline(Lang::Python, PY);
        let names: Vec<(&str, &str)> = syms.iter().map(|s| (s.kind, s.name.as_str())).collect();
        assert_eq!(
            names,
            vec![("function", "load"), ("class", "Store"), ("method", "get"), ("method", "put")]
        );
        assert_eq!((syms[1].start_line, syms[1].end_line), (9, 14));
        assert_eq!(find_symbols(&syms, "Store.put")[0].start_line, 13);

        let rs = "struct A;\nimpl Display for A {\n    fn fmt(&self) {}\n}\nfn main() {}\n";
        let names: Vec<String> = outline(Lang::Rust, rs).iter().map(|s| format!("{} {}", s.kind, s.name)).collect();
        assert_eq!(names, vec!["struct A", "impl Display for A", "method fmt", "fn main"]);

        let js = "const add = (a, b) => a + b;\nclass K { run() {} }\n";
        let names: Vec<String> = outline(Lang::JavaScript, js)
            .iter()
            .map(|s| format!("{} {}", s.kind, s.name))
            .collect();
        assert_eq!(names, vec!["function add", "class K", "method run"]);
    }

    #[test]
    fn syntax_regressions_are_detected() {
        assert!(syntax_issues(Lang::Python, PY).is_empty());
        let broken = PY.replace("def load(path):", "def load(path:");
        assert!(!syntax_issues(Lang::Python, &broken).is_empty());
        assert!(syntax_regression(Lang::Python, PY, &broken).is_some());
        assert!(syntax_regression(Lang::Python, &broken, &broken).is_none());
        assert!(syntax_regression(Lang::Rust, "fn a() {}\n", "fn a() {\n").is_some());
    }
}

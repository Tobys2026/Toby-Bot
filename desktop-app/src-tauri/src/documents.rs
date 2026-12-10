//! Document creation for the create_document tool. The model writes Markdown (or rows for
//! spreadsheets); this turns it into Word, PDF, OpenDocument, PowerPoint, Excel, CSV, HTML or
//! Markdown files. Word/PDF/ODT go Markdown -> HTML -> LibreOffice, slides go through a flat
//! ODF presentation, and spreadsheets are written natively.

use serde_json::Value;
use std::path::{Path, PathBuf};

pub const FORMATS: &[&str] = &[
    "docx", "pdf", "odt", "rtf", "pptx", "odp", "xlsx", "ods", "csv", "md", "html", "txt",
];

pub struct Created {
    pub path: PathBuf,
    pub detail: String,
}

fn arg<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

pub fn normalize_format(f: &str) -> Option<&'static str> {
    let f = f.trim().trim_start_matches('.').to_lowercase();
    let f = match f.as_str() {
        "word" | "doc" => "docx",
        "powerpoint" | "ppt" | "slides" | "presentation" => "pptx",
        "excel" | "xls" | "spreadsheet" => "xlsx",
        "markdown" => "md",
        "htm" => "html",
        "text" => "txt",
        other => other,
    }
    .to_string();
    FORMATS.iter().copied().find(|x| *x == f)
}

/// Output folder: the given directory, else Settings > documents folder.
pub fn target_dir(args: &Value) -> Result<PathBuf, String> {
    match arg(args, "directory") {
        Some(d) => crate::tools::resolve_path(d),
        None => Ok(PathBuf::from(crate::settings::get().documents_dir)),
    }
}

pub fn is_default_dir(dir: &Path) -> bool {
    dir.starts_with(PathBuf::from(crate::settings::get().documents_dir))
}

fn file_stem(args: &Value, title: &str) -> String {
    let raw = arg(args, "filename")
        .map(|f| {
            Path::new(f)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        })
        .unwrap_or_else(|| title.to_string());
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.,()&'".contains(c) { c } else { '-' })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() {
        "Document".into()
    } else {
        crate::tools::truncate(&cleaned, 80).trim_end_matches('…').trim().to_string()
    }
}

/// `dir/stem.ext`, or `stem (2).ext`... so nothing is ever overwritten.
fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..1000)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{stem}-{}.{ext}", crate::uuid_simple())))
}

/// Planned output path, for the approval prompt.
pub fn planned_path(args: &Value) -> Result<PathBuf, String> {
    let format = normalize_format(arg(args, "format").unwrap_or("docx")).ok_or("Unsupported format")?;
    let title = arg(args, "title").unwrap_or("Document");
    Ok(unique_path(&target_dir(args)?, &file_stem(args, title), format))
}

// --- markdown -> html --------------------------------------------------------------------

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn markdown_html(md: &str) -> String {
    use pulldown_cmark::{html, Options, Parser};
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut out = String::new();
    html::push_html(&mut out, Parser::new_ext(md, opts));
    // LibreOffice ignores CSS borders on imported tables but honours these attributes.
    out.replace("<table>", "<table border=\"1\" cellspacing=\"0\" cellpadding=\"6\" width=\"100%\">")
}

/// Leads with `# title` unless the content already opens with a top-level heading.
fn with_title(title: &str, md: &str) -> String {
    if md.trim_start().starts_with("# ") {
        md.to_string()
    } else {
        format!("# {title}\n\n{md}")
    }
}

fn html_page(title: &str, md: &str) -> String {
    format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"><title>{t}</title>
<style>
body {{ font-family: 'Liberation Sans', Arial, Helvetica, sans-serif; font-size: 11pt; color: #1f2937; line-height: 1.45; max-width: 46em; margin: 2em auto; padding: 0 1em; }}
h1, h2, h3, h4 {{ font-family: 'Liberation Sans', Arial, Helvetica, sans-serif; color: #1f3a5f; line-height: 1.2; }}
h1 {{ font-size: 22pt; margin-bottom: 0.4em; }}
h2 {{ font-size: 15pt; margin-top: 1.2em; }}
h3 {{ font-size: 12.5pt; }}
code, pre {{ font-family: 'Liberation Mono', 'DejaVu Sans Mono', monospace; font-size: 9.5pt; }}
pre {{ background: #f3f4f6; padding: 8px 10px; }}
table {{ border-collapse: collapse; }}
th {{ background: #e5e7eb; text-align: left; }}
blockquote {{ color: #4b5563; border-left: 3px solid #cbd5e1; margin-left: 0; padding-left: 1em; }}
</style></head>
<body>
{body}
</body></html>
"#,
        t = escape(title),
        body = markdown_html(&with_title(title, md))
    )
}

// --- slides ------------------------------------------------------------------------------

#[derive(Debug, Default, Clone, PartialEq)]
struct Slide {
    title: String,
    /// (indent level, text, is_bullet)
    items: Vec<(usize, String, bool)>,
    notes: Vec<String>,
}

fn strip_inline_md(s: &str) -> String {
    s.replace("**", "").replace("__", "").replace('`', "").trim().to_string()
}

fn parse_slides(md: &str) -> Vec<Slide> {
    let mut slides: Vec<Slide> = Vec::new();
    let mut cur: Option<Slide> = None;
    let mut in_notes = false;
    for raw in md.lines() {
        let line = raw.trim_end();
        let t = line.trim();
        if t.starts_with("# ") || t.starts_with("## ") || t.starts_with("### ") {
            if let Some(s) = cur.take() {
                slides.push(s);
            }
            cur = Some(Slide {
                title: strip_inline_md(t.trim_start_matches('#')),
                ..Default::default()
            });
            in_notes = false;
            continue;
        }
        if t == "---" || t == "***" {
            if let Some(s) = cur.take() {
                slides.push(s);
            }
            in_notes = false;
            continue;
        }
        if t.is_empty() {
            continue;
        }
        let slide = cur.get_or_insert_with(Slide::default);
        let lower = t.to_lowercase();
        if lower.starts_with("notes:") || lower.starts_with("speaker notes:") {
            in_notes = true;
            let rest = t.split_once(':').map(|x| x.1).unwrap_or("").trim();
            if !rest.is_empty() {
                slide.notes.push(rest.to_string());
            }
            continue;
        }
        if in_notes || t.starts_with("> ") {
            slide.notes.push(t.trim_start_matches("> ").to_string());
            continue;
        }
        // Table rows become plain lines ("North  |  10"); the separator row is dropped.
        if t.starts_with('|') {
            let cells: Vec<String> = t.trim_matches('|').split('|').map(strip_inline_md).collect();
            if !cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
            {
                slide.items.push((0, cells.join("   |   "), false));
            }
            continue;
        }
        let indent = (line.len() - line.trim_start().len()) / 2;
        let bullet = ["- ", "* ", "+ "]
            .iter()
            .find_map(|b| t.strip_prefix(b))
            .map(String::from)
            .or_else(|| {
                let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
                (digits > 0 && t[digits..].starts_with(". ")).then(|| t[digits + 2..].to_string())
            });
        match bullet {
            Some(b) => slide.items.push((indent.min(3), strip_inline_md(&b), true)),
            None => slide.items.push((0, strip_inline_md(t), false)),
        }
    }
    if let Some(s) = cur.take() {
        slides.push(s);
    }
    // Long slides continue on another slide instead of overflowing.
    let mut out = Vec::new();
    for s in slides.into_iter().filter(|s| !s.title.is_empty() || !s.items.is_empty()) {
        if s.items.len() <= 8 {
            out.push(s);
            continue;
        }
        for (i, chunk) in s.items.chunks(8).enumerate() {
            out.push(Slide {
                title: if i == 0 { s.title.clone() } else { format!("{} (cont.)", s.title) },
                items: chunk.to_vec(),
                notes: if i == 0 { s.notes.clone() } else { Vec::new() },
            });
        }
    }
    out
}

fn xml(s: &str) -> String {
    escape(s).replace('\'', "&apos;")
}

fn fodp(title: &str, subtitle: Option<&str>, slides: &[Slide]) -> String {
    let mut pages = String::new();
    // Title slide.
    pages.push_str(&format!(
        r#"<draw:page draw:name="Title" draw:master-page-name="Default" draw:style-name="dp1">
<draw:rect draw:style-name="accent" svg:x="0cm" svg:y="0cm" svg:width="1cm" svg:height="19.05cm"/>
<draw:frame draw:style-name="gr-title" svg:x="2.5cm" svg:y="6cm" svg:width="29cm" svg:height="4cm"><draw:text-box><text:p text:style-name="Pbig">{}</text:p></draw:text-box></draw:frame>
{}
</draw:page>
"#,
        xml(title),
        subtitle
            .map(|s| format!(r#"<draw:frame draw:style-name="gr-body" svg:x="2.5cm" svg:y="10.5cm" svg:width="29cm" svg:height="3cm"><draw:text-box><text:p text:style-name="Psub">{}</text:p></draw:text-box></draw:frame>"#, xml(s)))
            .unwrap_or_default()
    ));
    for (n, s) in slides.iter().enumerate() {
        let mut body = String::new();
        for (level, text, bullet) in &s.items {
            let style = format!("L{level}");
            if *bullet {
                // Nested lists express the indent level.
                let mut item = format!(r#"<text:p text:style-name="{style}">{}</text:p>"#, xml(text));
                for _ in 0..*level {
                    item = format!("<text:list><text:list-item>{item}</text:list-item></text:list>");
                }
                body.push_str(&format!(
                    r#"<text:list text:style-name="bullets"><text:list-item>{item}</text:list-item></text:list>"#
                ));
            } else {
                body.push_str(&format!(r#"<text:p text:style-name="Pplain">{}</text:p>"#, xml(text)));
            }
        }
        let notes = if s.notes.is_empty() {
            String::new()
        } else {
            let paras: String = s.notes.iter().map(|n| format!("<text:p>{}</text:p>", xml(n))).collect();
            format!(
                r#"<presentation:notes><draw:frame svg:x="2cm" svg:y="14cm" svg:width="17cm" svg:height="10cm"><draw:text-box>{paras}</draw:text-box></draw:frame></presentation:notes>"#
            )
        };
        pages.push_str(&format!(
            r#"<draw:page draw:name="Slide {num}" draw:master-page-name="Default" draw:style-name="dp1">
<draw:rect draw:style-name="accent" svg:x="0cm" svg:y="0cm" svg:width="0.5cm" svg:height="19.05cm"/>
<draw:frame draw:style-name="gr-title" svg:x="1.8cm" svg:y="0.9cm" svg:width="30cm" svg:height="2.6cm"><draw:text-box><text:p text:style-name="Ptitle">{title}</text:p></draw:text-box></draw:frame>
<draw:frame draw:style-name="gr-body" svg:x="1.8cm" svg:y="4cm" svg:width="30cm" svg:height="14cm"><draw:text-box>{body}</draw:text-box></draw:frame>
{notes}
</draw:page>
"#,
            num = n + 2,
            title = xml(&s.title)
        ));
    }
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation">
<office:styles>
<style:style style:name="base" style:family="graphic"><style:text-properties fo:font-family="'Liberation Sans'" fo:color="#1f2937"/></style:style>
<text:list-style style:name="bullets">
<text:list-level-style-bullet text:level="1" text:bullet-char="•" text:bullet-relative-size="100%"><style:list-level-properties text:space-before="0cm" text:min-label-width="0.8cm"/><style:text-properties fo:color="#2563eb"/></text:list-level-style-bullet>
<text:list-level-style-bullet text:level="2" text:bullet-char="–" text:bullet-relative-size="100%"><style:list-level-properties text:space-before="0.9cm" text:min-label-width="0.7cm"/></text:list-level-style-bullet>
<text:list-level-style-bullet text:level="3" text:bullet-char="•" text:bullet-relative-size="100%"><style:list-level-properties text:space-before="1.7cm" text:min-label-width="0.6cm"/></text:list-level-style-bullet>
<text:list-level-style-bullet text:level="4" text:bullet-char="–" text:bullet-relative-size="100%"><style:list-level-properties text:space-before="2.4cm" text:min-label-width="0.6cm"/></text:list-level-style-bullet>
</text:list-style>
</office:styles>
<office:automatic-styles>
<style:page-layout style:name="PM1"><style:page-layout-properties fo:page-width="33.867cm" fo:page-height="19.05cm" style:print-orientation="landscape"/></style:page-layout>
<style:style style:name="dp1" style:family="drawing-page"><style:drawing-page-properties draw:fill="solid" draw:fill-color="#ffffff"/></style:style>
<style:style style:name="accent" style:family="graphic"><style:graphic-properties draw:stroke="none" draw:fill="solid" draw:fill-color="#2563eb"/></style:style>
<style:style style:name="gr-title" style:family="graphic" style:parent-style-name="base"><style:graphic-properties draw:stroke="none" draw:fill="none" draw:textarea-vertical-align="middle" draw:auto-grow-height="false"/></style:style>
<style:style style:name="gr-body" style:family="graphic" style:parent-style-name="base"><style:graphic-properties draw:stroke="none" draw:fill="none" draw:textarea-vertical-align="top" draw:auto-grow-height="false"/></style:style>
<style:style style:name="Pbig" style:family="paragraph"><style:text-properties fo:font-size="40pt" fo:font-weight="bold" fo:color="#111827"/></style:style>
<style:style style:name="Psub" style:family="paragraph"><style:text-properties fo:font-size="22pt" fo:color="#4b5563"/></style:style>
<style:style style:name="Ptitle" style:family="paragraph"><style:text-properties fo:font-size="30pt" fo:font-weight="bold" fo:color="#111827"/></style:style>
<style:style style:name="L0" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.35cm"/><style:text-properties fo:font-size="22pt" fo:color="#1f2937"/></style:style>
<style:style style:name="L1" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.25cm"/><style:text-properties fo:font-size="19pt" fo:color="#374151"/></style:style>
<style:style style:name="L2" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2cm"/><style:text-properties fo:font-size="17pt" fo:color="#4b5563"/></style:style>
<style:style style:name="L3" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2cm"/><style:text-properties fo:font-size="16pt" fo:color="#4b5563"/></style:style>
<style:style style:name="Pplain" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.35cm"/><style:text-properties fo:font-size="21pt" fo:color="#1f2937"/></style:style>
</office:automatic-styles>
<office:master-styles><style:master-page style:name="Default" style:page-layout-name="PM1" draw:style-name="dp1"/></office:master-styles>
<office:body><office:presentation>
{pages}</office:presentation></office:body>
</office:document>
"##
    )
}

// --- spreadsheets ------------------------------------------------------------------------

type Table = (String, Vec<Vec<String>>);

fn cell_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Sheets from `sheets: [{name, rows: [[...]]}]`, or from Markdown tables in `content`.
fn tables(args: &Value) -> Vec<Table> {
    if let Some(Value::Array(sheets)) = args.get("sheets") {
        let parsed: Vec<Table> = sheets
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let rows = s.get("rows")?.as_array()?;
                let rows: Vec<Vec<String>> = rows
                    .iter()
                    .filter_map(|r| r.as_array().map(|c| c.iter().map(cell_string).collect()))
                    .collect();
                let name = s
                    .get("name")
                    .and_then(|n| n.as_str())
                    .map(String::from)
                    .unwrap_or_else(|| format!("Sheet{}", i + 1));
                Some((name, rows))
            })
            .collect();
        if !parsed.is_empty() {
            return parsed;
        }
    }
    let content = arg(args, "content").unwrap_or("");
    let mut out: Vec<Table> = Vec::new();
    let mut heading = String::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let flush = |rows: &mut Vec<Vec<String>>, out: &mut Vec<Table>, heading: &str| {
        if !rows.is_empty() {
            let name = if heading.is_empty() {
                format!("Sheet{}", out.len() + 1)
            } else {
                heading.to_string()
            };
            out.push((name, std::mem::take(rows)));
        }
    };
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('|') {
            let cells: Vec<String> = t.trim_matches('|').split('|').map(|c| c.trim().to_string()).collect();
            if cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
            {
                continue; // separator row
            }
            rows.push(cells);
        } else {
            flush(&mut rows, &mut out, &heading);
            if let Some(h) = t.strip_prefix('#') {
                heading = h.trim_start_matches('#').trim().to_string();
            }
        }
    }
    flush(&mut rows, &mut out, &heading);
    out
}

fn sheet_name(name: &str, used: &mut Vec<String>) -> String {
    let mut n: String = name
        .chars()
        .filter(|c| !"[]:*?/\\".contains(*c))
        .collect::<String>()
        .trim()
        .to_string();
    if n.is_empty() {
        n = format!("Sheet{}", used.len() + 1);
    }
    n = n.chars().take(31).collect();
    let mut candidate = n.clone();
    let mut i = 2;
    while used.iter().any(|u| u.eq_ignore_ascii_case(&candidate)) {
        candidate = format!("{} ({i})", n.chars().take(26).collect::<String>());
        i += 1;
    }
    used.push(candidate.clone());
    candidate
}

fn write_xlsx(path: &Path, tables: &[Table]) -> Result<(), String> {
    use rust_xlsxwriter::{Color, Format, FormatBorder, Workbook};
    let mut wb = Workbook::new();
    let header = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0xE5E7EB))
        .set_border_bottom(FormatBorder::Thin);
    let mut used = Vec::new();
    for (name, rows) in tables {
        let ws = wb.add_worksheet();
        ws.set_name(sheet_name(name, &mut used)).map_err(|e| e.to_string())?;
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                let (r16, c16) = (r as u32, c as u16);
                let res = if r == 0 {
                    ws.write_string_with_format(r16, c16, cell, &header).map(|_| ())
                } else if let Some(f) = cell.strip_prefix('=') {
                    ws.write_formula(r16, c16, format!("={f}").as_str()).map(|_| ())
                } else if let Ok(n) = cell.replace(',', "").parse::<f64>().map_err(|_| ()).and_then(|n| {
                    if cell.starts_with('0') && cell.len() > 1 && !cell.contains('.') {
                        Err(())
                    } else {
                        Ok(n)
                    }
                }) {
                    // Leading zeros (IDs, phone numbers) stay text.
                    ws.write_number(r16, c16, n).map(|_| ())
                } else if cell.eq_ignore_ascii_case("true") || cell.eq_ignore_ascii_case("false") {
                    ws.write_boolean(r16, c16, cell.eq_ignore_ascii_case("true")).map(|_| ())
                } else {
                    ws.write_string(r16, c16, cell).map(|_| ())
                };
                res.map_err(|e| e.to_string())?;
            }
        }
        if rows.len() > 1 {
            ws.set_freeze_panes(1, 0).map_err(|e| e.to_string())?;
        }
        ws.autofit();
    }
    wb.save(path).map_err(|e| format!("Could not write the spreadsheet: {e}"))
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

// --- create ------------------------------------------------------------------------------

/// Builds the file. Blocking (LibreOffice can take a few seconds).
pub fn create(args: &Value) -> Result<Created, String> {
    let format = normalize_format(arg(args, "format").unwrap_or("docx"))
        .ok_or_else(|| format!("Unsupported format. Use one of: {}", FORMATS.join(", ")))?;
    let title = arg(args, "title").unwrap_or("Document").to_string();
    let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let dir = target_dir(args)?;
    crate::tools::check_writable(&dir.join("x"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let path = unique_path(&dir, &file_stem(args, &title), format);
    let tmp = PathBuf::from(format!("/dev/shm/tobybot-doc-{}", crate::uuid_simple()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    let result = (|| -> Result<String, String> {
        match format {
            "md" | "txt" => {
                if content.trim().is_empty() {
                    return Err("content is empty".into());
                }
                let body = if format == "md" {
                    with_title(&title, &content)
                } else {
                    content.clone()
                };
                std::fs::write(&path, body).map_err(|e| e.to_string())?;
                Ok(format!("{} words", content.split_whitespace().count()))
            }
            "html" => {
                std::fs::write(&path, html_page(&title, &content)).map_err(|e| e.to_string())?;
                Ok(format!("{} words", content.split_whitespace().count()))
            }
            "docx" | "pdf" | "odt" | "rtf" => {
                if content.trim().is_empty() {
                    return Err("content is empty".into());
                }
                let html = tmp.join("doc.html");
                std::fs::write(&html, html_page(&title, &content)).map_err(|e| e.to_string())?;
                let target = match format {
                    "docx" => "docx:MS Word 2007 XML",
                    "pdf" => "pdf:writer_pdf_Export",
                    "odt" => "odt:writer8",
                    _ => "rtf:Rich Text Format",
                };
                let produced = crate::attachments::soffice_convert(&html, target, Some("HTML (StarWriter)"), &tmp)?;
                std::fs::copy(&produced, &path).map_err(|e| e.to_string())?;
                Ok(format!("{} words", content.split_whitespace().count()))
            }
            "pptx" | "odp" => {
                let slides = parse_slides(&content);
                if slides.is_empty() {
                    return Err("No slides found. Start each slide with a '## Title' line followed by '- bullet' lines.".into());
                }
                let src = tmp.join("slides.fodp");
                std::fs::write(&src, fodp(&title, arg(args, "subtitle"), &slides)).map_err(|e| e.to_string())?;
                let target = if format == "pptx" {
                    "pptx:Impress Office Open XML"
                } else {
                    "odp:impress8"
                };
                let produced = crate::attachments::soffice_convert(&src, target, None, &tmp)?;
                std::fs::copy(&produced, &path).map_err(|e| e.to_string())?;
                Ok(format!("{} slides", slides.len() + 1))
            }
            "xlsx" | "ods" | "csv" => {
                let tables = tables(args);
                if tables.is_empty() || tables.iter().all(|t| t.1.is_empty()) {
                    return Err(
                        "No rows found. Pass sheets=[{name, rows:[[header, ...], [value, ...]]}] or Markdown tables in content.".into(),
                    );
                }
                if format == "csv" {
                    let csv: String = tables[0]
                        .1
                        .iter()
                        .map(|r| r.iter().map(|c| csv_escape(c)).collect::<Vec<_>>().join(",") + "\n")
                        .collect();
                    std::fs::write(&path, csv).map_err(|e| e.to_string())?;
                    return Ok(format!("{} rows", tables[0].1.len()));
                }
                let xlsx = if format == "xlsx" { path.clone() } else { tmp.join("sheet.xlsx") };
                write_xlsx(&xlsx, &tables)?;
                if format == "ods" {
                    let produced = crate::attachments::soffice_convert(&xlsx, "ods:calc8", None, &tmp)?;
                    std::fs::copy(&produced, &path).map_err(|e| e.to_string())?;
                }
                let rows: usize = tables.iter().map(|t| t.1.len()).sum();
                Ok(format!(
                    "{} sheet{}, {rows} rows",
                    tables.len(),
                    if tables.len() == 1 { "" } else { "s" }
                ))
            }
            _ => Err("Unsupported format".into()),
        }
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    if result.is_err() && path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    Ok(Created { path, detail: result? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_are_split_on_headings() {
        let md = "## Intro\n- One\n  - Nested\n- Two\nNotes: say hi\n\n## Numbers\n1. First\n2. Second\nPlain line\n";
        let s = parse_slides(md);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].title, "Intro");
        assert_eq!(
            s[0].items,
            vec![(0, "One".into(), true), (1, "Nested".into(), true), (0, "Two".into(), true)]
        );
        assert_eq!(s[0].notes, vec!["say hi".to_string()]);
        assert_eq!(s[1].items[2], (0, "Plain line".into(), false));
        let long: String = (0..12).map(|i| format!("- item {i}\n")).collect();
        let s = parse_slides(&format!("## Big\n{long}"));
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].title, "Big (cont.)");
    }

    #[test]
    fn markdown_tables_become_sheets() {
        let args = serde_json::json!({ "content": "# Sales\n| Region | Total |\n|---|---|\n| North | 10 |\n\n# Costs\n| Item | Cost |\n| --- | ---: |\n| Rent | 5 |" });
        let t = tables(&args);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].0, "Sales");
        assert_eq!(t[0].1, vec![vec!["Region", "Total"], vec!["North", "10"]]);
        assert_eq!(t[1].1.len(), 2);
    }

    /// Needs LibreOffice: `cargo test --lib documents -- --ignored`.
    #[test]
    #[ignore]
    fn every_format_round_trips_through_extraction() {
        // TOBYBOT_KEEP_TEST_DOCS=<folder> keeps the files there for a look.
        let keep = std::env::var_os("TOBYBOT_KEEP_TEST_DOCS").map(PathBuf::from);
        let dir = keep
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join(format!("tobybot-doc-test-{}", crate::uuid_simple())));
        let md = "## Findings\n- Revenue grew **12%**\n- Costs fell\n\n| Region | Total |\n|---|---|\n| North | 10 |\n| South | 0042 |\n\nNotes: mention the north";
        for format in FORMATS {
            let args = serde_json::json!({ "title": "Quarterly Review", "format": format, "content": md, "subtitle": "Q3", "directory": dir.to_string_lossy() });
            let created = create(&args).unwrap_or_else(|e| panic!("{format}: {e}"));
            assert!(created.path.exists(), "{format}");
            if let Some(text) = crate::attachments::document_text(&created.path) {
                let text = text.unwrap_or_else(|e| panic!("{format} extract: {e}"));
                let expect = if matches!(*format, "xlsx" | "ods" | "csv") {
                    "North"
                } else {
                    "Revenue grew"
                };
                assert!(text.contains(expect), "{format}: {text}");
            }
            println!("{format}: {} ({})", created.path.display(), created.detail);
        }
        let again =
            create(&serde_json::json!({ "title": "Quarterly Review", "format": "md", "content": "x", "directory": dir.to_string_lossy() }))
                .unwrap();
        assert!(again.path.to_string_lossy().ends_with("Quarterly Review (2).md"));
        if keep.is_none() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn formats_and_names_are_normalized() {
        assert_eq!(normalize_format("Word"), Some("docx"));
        assert_eq!(normalize_format(".PPTX"), Some("pptx"));
        assert_eq!(normalize_format("exe"), None);
        assert_eq!(file_stem(&serde_json::json!({}), "Q3 / Q4 report"), "Q3 - Q4 report");
        let mut used = Vec::new();
        assert_eq!(sheet_name("Data", &mut used), "Data");
        assert_eq!(sheet_name("data", &mut used), "data (2)");
    }
}

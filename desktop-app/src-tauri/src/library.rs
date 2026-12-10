//! Local document library: text, markdown, PDF and office files in one folder, chunked and embedded
//! with an Ollama embedding model. Falls back to keyword search without an index.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

static LOCK: Mutex<()> = Mutex::new(());
/// The parsed index, reused until the file on disk changes (it holds every embedding, so
/// parsing it per query is slow).
type CachedIndex = (Option<SystemTime>, u64, Arc<Index>);
type CachedChunks = (u64, Arc<Vec<String>>);
static INDEX_CACHE: Mutex<Option<CachedIndex>> = Mutex::new(None);
/// Extracted, chunked text per file for keyword search, keyed by path and checked by mtime.
static TEXT_CACHE: LazyLock<Mutex<HashMap<String, CachedChunks>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

const CHUNK_CHARS: usize = 1200;
const CHUNK_OVERLAP: usize = 200;
/// Read through `attachments::document_text` (LibreOffice / calamine).
const DOC_EXTS: &[&str] = &["docx", "doc", "odt", "rtf", "pptx", "ppt", "odp", "xlsx", "xls", "ods"];
const TEXT_EXTS: &[&str] = &[
    "md", "txt", "rst", "org", "csv", "json", "yaml", "yml", "toml", "html", "rs", "py", "js", "ts", "sh", "c", "cpp", "h", "go", "java",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Chunk {
    path: String,
    text: String,
    vec: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Index {
    model: String,
    /// path -> modified time (unix secs) when indexed
    files: HashMap<String, u64>,
    chunks: Vec<Chunk>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LibraryStatus {
    pub dir: String,
    pub files: usize,
    pub chunks: usize,
    pub model: String,
    pub indexed: bool,
}

fn index_path() -> PathBuf {
    crate::settings::data_dir().join("library_index.json")
}

fn load_index() -> Arc<Index> {
    let meta = std::fs::metadata(index_path()).ok();
    let stamp = (
        meta.as_ref().and_then(|m| m.modified().ok()),
        meta.as_ref().map(|m| m.len()).unwrap_or(0),
    );
    let mut cache = INDEX_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((modified, len, idx)) = cache.as_ref() {
        if (*modified, *len) == stamp {
            return idx.clone();
        }
    }
    let idx: Arc<Index> = Arc::new(
        std::fs::read_to_string(index_path())
            .ok()
            .and_then(|d| serde_json::from_str(&d).ok())
            .unwrap_or_default(),
    );
    *cache = Some((stamp.0, stamp.1, idx.clone()));
    idx
}

pub fn library_dir() -> PathBuf {
    let dir = PathBuf::from(crate::settings::get().library_dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn status() -> LibraryStatus {
    let idx = load_index();
    LibraryStatus {
        dir: library_dir().to_string_lossy().to_string(),
        files: idx.files.len(),
        chunks: idx.chunks.len(),
        model: idx.model.clone(),
        indexed: !idx.chunks.is_empty(),
    }
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if p.is_dir() {
            collect_files(&p, out, depth + 1);
        } else if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
            let ext = ext.to_lowercase();
            if ext == "pdf" || TEXT_EXTS.contains(&ext.as_str()) || DOC_EXTS.contains(&ext.as_str()) {
                out.push(p);
            }
        }
    }
}

fn read_document(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    if ext == "pdf" || DOC_EXTS.contains(&ext.as_str()) {
        // Scanned PDFs come back as OCR text.
        return crate::attachments::document_text(path)?.ok();
    }
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > 2_000_000 {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    Some(if ext == "html" { crate::web::html_to_text(&text) } else { text })
}

fn chunk_text(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + CHUNK_CHARS).min(chars.len());
        let piece: String = chars[start..end].iter().collect();
        if !piece.trim().is_empty() {
            out.push(piece.trim().to_string());
        }
        if end == chars.len() {
            break;
        }
        start = end - CHUNK_OVERLAP;
    }
    out
}

async fn embed(model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client
        .post("http://localhost:11434/api/embed")
        .json(&serde_json::json!({ "model": model, "input": inputs }))
        .send()
        .await
        .map_err(|e| format!("Ollama embed request failed: {e}"))?;
    if !res.status().is_success() {
        let body = res.text().await.unwrap_or_default();
        if body.contains("not found") {
            return Err(format!(
                "Embedding model '{model}' is not installed. Install it from Models (ollama pull {model})."
            ));
        }
        return Err(format!("Embedding failed: {body}"));
    }
    let val: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    let arr = val
        .get("embeddings")
        .and_then(|e| e.as_array())
        .ok_or("No embeddings in response")?;
    Ok(arr
        .iter()
        .map(|v| {
            v.as_array()
                .map(|xs| xs.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect())
                .unwrap_or_default()
        })
        .collect())
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Re-embeds new or changed files and drops deleted ones.
pub async fn reindex() -> Result<LibraryStatus, String> {
    let model = crate::settings::get().embed_model;
    let dir = library_dir();
    let mut files = Vec::new();
    collect_files(&dir, &mut files, 0);

    let mut idx: Index = (*load_index()).clone();
    if idx.model != model {
        idx = Index {
            model: model.clone(),
            ..Default::default()
        };
    }
    let present: HashMap<String, u64> = files.iter().map(|p| (p.to_string_lossy().to_string(), mtime(p))).collect();
    let stale: Vec<String> = idx
        .files
        .iter()
        .filter(|(p, t)| present.get(*p) != Some(*t))
        .map(|(p, _)| p.clone())
        .collect();
    idx.chunks.retain(|c| !stale.contains(&c.path) && present.contains_key(&c.path));
    idx.files.retain(|p, _| present.contains_key(p) && !stale.contains(p));

    // Files finished before an embedding error are kept, so a retry resumes instead of starting over.
    let mut failure = None;
    'files: for (path, t) in &present {
        if idx.files.contains_key(path) {
            continue;
        }
        let doc_path = PathBuf::from(path);
        let Some(text) = tokio::task::spawn_blocking(move || read_document(&doc_path)).await.ok().flatten() else {
            continue;
        };
        let pieces = chunk_text(&text);
        let mut file_chunks = Vec::new();
        for batch in pieces.chunks(16) {
            match embed(&model, batch).await {
                Ok(vecs) => {
                    for (text, vec) in batch.iter().zip(vecs) {
                        file_chunks.push(Chunk {
                            path: path.clone(),
                            text: text.clone(),
                            vec,
                        });
                    }
                }
                Err(e) => {
                    failure = Some(e);
                    break 'files;
                }
            }
        }
        idx.chunks.extend(file_chunks);
        idx.files.insert(path.clone(), *t);
    }

    let json = serde_json::to_string(&idx).map_err(|e| e.to_string())?;
    {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::settings::write_private(&index_path(), &json)?;
    }
    match failure {
        Some(e) => Err(e),
        None => Ok(status()),
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

fn display_path(p: &str) -> String {
    let dir = library_dir().to_string_lossy().to_string();
    p.strip_prefix(&dir)
        .map(|s| s.trim_start_matches('/').to_string())
        .unwrap_or_else(|| p.to_string())
}

pub async fn search(query: &str) -> Result<String, String> {
    let idx = load_index();
    if !idx.chunks.is_empty() {
        if let Ok(qv) = embed(&idx.model, &[query.to_string()]).await {
            if let Some(qv) = qv.first() {
                let mut scored: Vec<(f32, &Chunk)> = idx.chunks.iter().map(|c| (cosine(qv, &c.vec), c)).collect();
                scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                let out: Vec<String> = scored
                    .iter()
                    .take(5)
                    .filter(|(s, _)| *s > 0.3)
                    .map(|(s, c)| {
                        format!(
                            "[{}] (score {:.2})\n{}",
                            display_path(&c.path),
                            s,
                            crate::tools::truncate(&c.text, 900)
                        )
                    })
                    .collect();
                if !out.is_empty() {
                    return Ok(out.join("\n\n"));
                }
            }
        }
    }
    let query = query.to_string();
    tokio::task::spawn_blocking(move || keyword_search(&query))
        .await
        .map_err(|e| e.to_string())?
}

/// Chunked text of a document, re-extracted only when the file changes (PDF extraction is slow).
fn document_chunks(path: &Path) -> Option<Arc<Vec<String>>> {
    let key = path.to_string_lossy().to_string();
    let t = mtime(path);
    if let Some((cached_t, chunks)) = TEXT_CACHE.lock().ok()?.get(&key) {
        if *cached_t == t {
            return Some(chunks.clone());
        }
    }
    let chunks = Arc::new(chunk_text(&read_document(path)?));
    if let Ok(mut cache) = TEXT_CACHE.lock() {
        cache.insert(key, (t, chunks.clone()));
    }
    Some(chunks)
}

fn keyword_search(query: &str) -> Result<String, String> {
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .filter(|t| t.len() > 2)
        .map(String::from)
        .collect();
    if terms.is_empty() {
        return Ok("No results.".into());
    }
    let mut files = Vec::new();
    collect_files(&library_dir(), &mut files, 0);
    let mut hits: Vec<(usize, String)> = Vec::new();
    for f in files {
        let Some(chunks) = document_chunks(&f) else { continue };
        for piece in chunks.iter() {
            let lower = piece.to_lowercase();
            let score = terms.iter().filter(|t| lower.contains(t.as_str())).count();
            if score > 0 {
                hits.push((
                    score,
                    format!("[{}]\n{}", display_path(&f.to_string_lossy()), crate::tools::truncate(piece, 900)),
                ));
            }
        }
    }
    if hits.is_empty() {
        return Ok(format!("Nothing in the library ({}) matches.", library_dir().display()));
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    Ok(hits.into_iter().take(5).map(|(_, s)| s).collect::<Vec<_>>().join("\n\n"))
}

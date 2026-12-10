// Code view: a Monaco editor with an assistant that fixes code through targeted, reviewable
// edits. Toby Bot finds the exact lines, proposes changes, and the user accepts or rejects each
// one (optionally saying why). Accepted changes are applied as one undoable step; rejections,
// reasons and later rewrites of Toby Bot's code are what it learns from (see feedback.rs).
//
// Uses helpers main.js exposes on window.tobyApp.

const app = () => window.tobyApp;
const $ = (id) => document.getElementById(id);

const EXT = {
  python: "py",
  shell: "sh",
  javascript: "js",
  typescript: "ts",
  rust: "rs",
  go: "go",
  c: "c",
  cpp: "cpp",
  java: "java",
  json: "json",
  css: "css",
  html: "html",
  markdown: "md",
  yaml: "yml",
  sql: "sql",
  ini: "toml",
  xml: "xml",
  plaintext: "txt",
};
const LANG_LABELS = {
  plaintext: "Plain text",
  python: "Python",
  shell: "Bash",
  javascript: "JavaScript",
  typescript: "TypeScript",
  rust: "Rust",
  go: "Go",
  c: "C",
  cpp: "C++",
  java: "Java",
  json: "JSON",
  css: "CSS",
  html: "HTML",
  markdown: "Markdown",
  yaml: "YAML",
  sql: "SQL",
  ini: "TOML/INI",
  xml: "XML",
};
const STORE_KEY = "hermes_ide_session";

let monaco = null;
let monacoPromise = null;
let editor = null;
let diffEditor = null;
let buffers = [];
let active = null;
let untitledCount = 0;
let busy = null; // { turnId, bufferId }
let review = null; // pending proposal
let run = null; // { runId, output }
let diagTimer = null;
let starting = null;
let restoring = false;

// --- Monaco ----------------------------------------------------------------------------

function loadMonaco() {
  if (monacoPromise) return monacoPromise;
  monacoPromise = new Promise((resolve, reject) => {
    const workerFor = {
      json: "json",
      css: "css",
      scss: "css",
      less: "css",
      html: "html",
      handlebars: "html",
      razor: "html",
      typescript: "ts",
      javascript: "ts",
    };
    // Same-origin worker scripts: the CSP blocks the blob: workers Monaco makes by default.
    const env = {
      getWorker: (_id, label) => new Worker(`vendor/monaco/workers/${workerFor[label] || "editor"}.worker.js`),
    };
    self.MonacoEnvironment = env;
    const script = document.createElement("script");
    script.src = "vendor/monaco/vs/loader.js";
    script.onload = () => {
      window.require.config({ paths: { vs: "vendor/monaco/vs" } });
      window.require(
        ["vs/editor/editor.main"],
        () => {
          // editor.main installs its own blob-based factory on load; put ours back. Workers
          // are created on first use, so nothing has used the other one yet.
          self.MonacoEnvironment = env;
          resolve(window.monaco);
        },
        (err) => reject(err),
      );
    };
    script.onerror = () => reject(new Error("The editor files are missing. Run `npm install` in desktop-app."));
    document.head.appendChild(script);
  });
  return monacoPromise;
}

function defineTheme() {
  monaco.editor.defineTheme("hermes-dark", {
    base: "vs-dark",
    inherit: true,
    rules: [],
    colors: {
      "editor.background": "#0e0f11",
      "editorGutter.background": "#0e0f11",
      "editor.lineHighlightBackground": "#17181b",
      "editor.lineHighlightBorder": "#00000000",
      "editorLineNumber.foreground": "#4b4c55",
      "editorLineNumber.activeForeground": "#a3a3ab",
      "editorCursor.foreground": "#4fd1b0",
      "editor.selectionBackground": "#4fd1b040",
      "editorIndentGuide.background1": "#24252a",
      "editorWidget.background": "#17181b",
      "editorWidget.border": "#33343a",
      "minimap.background": "#0e0f11",
      "scrollbarSlider.background": "#ffffff14",
      "diffEditor.insertedTextBackground": "#4fd1b026",
      "diffEditor.removedTextBackground": "#f0707026",
      "diffEditor.insertedLineBackground": "#4fd1b014",
      "diffEditor.removedLineBackground": "#f0707014",
    },
  });
}

// --- buffers -----------------------------------------------------------------------------

function uid() {
  return `buf_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 7)}`;
}

function guessLanguage(text) {
  const t = text.slice(0, 4000);
  const first = t.split("\n", 1)[0];
  if (first.startsWith("#!")) {
    if (first.includes("python")) return "python";
    if (first.includes("node")) return "javascript";
    if (/\b(ba|z)?sh\b/.test(first)) return "shell";
  }
  if (/^\s*(fn |pub fn |use [a-z_]+::|impl |struct \w+ \{|#\[derive)/m.test(t)) return "rust";
  if (/^package \w+\s*$/m.test(t) && /\bfunc \w+\(/.test(t)) return "go";
  if (/^\s*#include\s*[<"]/m.test(t)) return /\b(std::|class |template\s*<|namespace )/.test(t) ? "cpp" : "c";
  if (/\bpublic (static )?(class|void|int)\b/.test(t)) return "java";
  if (/^\s*(def |class \w+(\(.*\))?:|import \w+|from [\w.]+ import )/m.test(t)) return "python";
  if (/^\s*(interface |type \w+ =|.*: (string|number|boolean)\b)/m.test(t) && /\b(const|let|function)\b/.test(t))
    return "typescript";
  if (/\b(const|let|var|function)\b|=>|require\(|import .* from /.test(t)) return "javascript";
  if (/^\s*(if \[|for \w+ in |echo |export \w+=|\w+\(\) \{)/m.test(t)) return "shell";
  if (/^\s*[{[]/.test(t)) {
    try {
      JSON.parse(text);
      return "json";
    } catch (_) {}
  }
  if (/^\s*<(!doctype|html|div|head|body)/i.test(t)) return "html";
  return "plaintext";
}

function bufferName(b) {
  return b.name + (b.dirty ? " •" : "");
}

function makeBuffer({ name, path = null, language = "plaintext", content = "" }) {
  const model = monaco.editor.createModel(content, language);
  const b = {
    id: uid(),
    name,
    path,
    language,
    model,
    dirty: false,
    savedVersion: model.getAlternativeVersionId(),
    thread: [],
    tracked: [],
  };
  b.base = path ? fingerprint(content) : null;
  model.onDidChangeContent(() => {
    b.dirty = model.getAlternativeVersionId() !== b.savedVersion;
    // A pasted script in an untitled plain-text buffer: detect what it is.
    if (!b.path && b.language === "plaintext" && model.getValueLength() > 20) {
      const lang = guessLanguage(model.getValue());
      if (lang !== "plaintext") setLanguage(b, lang);
    }
    renderTabs();
    scheduleDiagnostics(b);
    schedulePersist();
  });
  buffers.push(b);
  return b;
}

function setLanguage(b, lang) {
  b.language = lang;
  monaco.editor.setModelLanguage(b.model, lang);
  if (!b.path && /^untitled-\d+/.test(b.name)) b.name = b.name.replace(/(\.\w+)?$/, `.${EXT[lang] || "txt"}`);
  if (b === active) $("code-lang-select").value = lang;
  renderTabs();
}

function newBuffer(content = "", language = "plaintext") {
  untitledCount += 1;
  const b = makeBuffer({ name: `untitled-${untitledCount}.${EXT[language] || "txt"}`, language, content });
  activate(b);
  return b;
}

function activate(b) {
  if (!b) return;
  if (active && editor) active.viewState = editor.saveViewState();
  active = b;
  editor.setModel(b.model);
  if (b.viewState) editor.restoreViewState(b.viewState);
  $("code-lang-select").value = b.language in LANG_LABELS ? b.language : "plaintext";
  $("code-empty").hidden = true;
  $("code-editor-host").hidden = !!review;
  renderTabs();
  renderThread();
  updateScope();
  scheduleDiagnostics(b);
  editor.focus();
  persist();
}

function closeBuffer(b) {
  if (busy && busy.bufferId === b.id) {
    app().showToastNotification("Toby Bot is working on this file. Stop it first.");
    return;
  }
  if (b.dirty && !confirm(`${b.name} has unsaved changes. Close it anyway?`)) return;
  const i = buffers.indexOf(b);
  buffers.splice(i, 1);
  b.model.dispose();
  if (active === b) {
    active = null;
    const next = buffers[Math.min(i, buffers.length - 1)];
    if (next) activate(next);
    else showEmpty();
  }
  renderTabs();
  persist();
}

function showEmpty() {
  editor.setModel(null);
  $("code-empty").hidden = false;
  renderThread();
}

function renderTabs() {
  const host = $("code-tabs");
  host.innerHTML = "";
  buffers.forEach((b) => {
    const tab = document.createElement("div");
    tab.className = `code-tab${b === active ? " active" : ""}${b.dirty ? " dirty" : ""}`;
    tab.title = b.path || "Not saved yet";
    const label = document.createElement("span");
    label.textContent = bufferName(b);
    const close = document.createElement("button");
    close.type = "button";
    close.className = "code-tab-close";
    close.textContent = "✕";
    close.title = "Close";
    close.addEventListener("click", (e) => {
      e.stopPropagation();
      closeBuffer(b);
    });
    tab.append(label, close);
    tab.addEventListener("click", () => activate(b));
    host.appendChild(tab);
  });
}

let persistTimer = null;
function schedulePersist() {
  clearTimeout(persistTimer);
  persistTimer = setTimeout(persist, 300);
}

// Enough to tell whether a file changed on disk since its unsaved copy was kept.
function fingerprint(text) {
  let h = 0;
  for (let i = 0; i < text.length; i++) h = (Math.imul(h, 31) + text.charCodeAt(i)) | 0;
  return `${text.length}:${h}`;
}

// localStorage holds only a few MB, so the text of big tabs goes to IndexedDB.
const BIG = 300000;
let bigDb = null;

function bigStore(mode) {
  bigDb ||= new Promise((resolve, reject) => {
    const open = indexedDB.open("hermes_ide", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("drafts");
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  });
  return bigDb.then((db) => db.transaction("drafts", mode).objectStore("drafts"));
}

async function readBig(key) {
  try {
    const store = await bigStore("readonly");
    return await new Promise((resolve) => {
      const get = store.get(key);
      get.onsuccess = () => resolve(get.result ?? null);
      get.onerror = () => resolve(null);
    });
  } catch (_) {
    return null;
  }
}

/// Replaces the stored big texts with the current ones, in one transaction.
async function writeBig(entries) {
  try {
    const store = await bigStore("readwrite");
    store.clear();
    entries.forEach(([key, text]) => store.put(text, key));
  } catch (e) {
    console.warn("Could not keep unsaved text:", e);
  }
}

function persist() {
  // Half-restored tabs must not replace the stored list.
  if (restoring) return;
  try {
    const big = [];
    const items = buffers.map((b) => {
      const item = b.path ? { path: b.path } : { name: b.name, language: b.language };
      // A saved file with no changes is read from disk again.
      if (b.path && !b.dirty) return item;
      if (b.path) item.base = b.base;
      if (b.model.getValueLength() < BIG) item[b.path ? "draft" : "content"] = b.model.getValue();
      else {
        item.big = b.id;
        big.push([b.id, b.model.getValue()]);
      }
      return item;
    });
    writeBig(big);
    localStorage.setItem(STORE_KEY, JSON.stringify({ items, active: buffers.indexOf(active) }));
  } catch (_) {}
}

async function restore() {
  let saved = null;
  try {
    saved = JSON.parse(localStorage.getItem(STORE_KEY) || "null");
  } catch (_) {}
  if (!saved || !Array.isArray(saved.items)) return;
  for (const item of saved.items) {
    if (item.big) item[item.path ? "draft" : "content"] = await readBig(item.big);
    if (item.path) {
      let f = null;
      try {
        f = await app().invokeTauri("ide_read_file", { path: item.path });
      } catch (_) {}
      const draft = typeof item.draft === "string" ? item.draft : null;
      if (f) {
        const b = makeBuffer(f);
        b.path = f.path;
        if (draft !== null && draft !== f.content) {
          b.model.setValue(draft);
          if (item.base && item.base !== b.base) {
            app().showToastNotification(`${b.name} changed on disk. The tab shows your unsaved version.`);
            b.base = item.base;
          }
        }
      } else if (draft !== null) {
        // The file is gone or unreadable: keep the unsaved text anyway.
        const b = makeBuffer({ name: item.path.split("/").pop(), path: item.path, content: draft });
        b.savedVersion = -1;
        b.dirty = true;
        b.base = item.base;
      }
    } else if (item.content) {
      untitledCount += 1;
      makeBuffer({
        name: item.name || `untitled-${untitledCount}.txt`,
        language: item.language || "plaintext",
        content: item.content,
      });
    }
  }
  const b = buffers[saved.active] || buffers[0];
  if (b) activate(b);
}

// --- files -------------------------------------------------------------------------------

async function openPath(path) {
  await ensureStarted();
  const existing = buffers.find((b) => b.path === path);
  if (existing) {
    activate(existing);
    try {
      const f = await app().invokeTauri("ide_read_file", { path });
      if (!existing.dirty && f.content !== existing.model.getValue()) {
        existing.base = fingerprint(f.content);
        existing.model.setValue(f.content);
        existing.savedVersion = existing.model.getAlternativeVersionId();
        existing.dirty = false;
        renderTabs();
      }
    } catch (_) {}
    return;
  }
  try {
    const f = await app().invokeTauri("ide_read_file", { path });
    const b = makeBuffer(f);
    b.path = f.path;
    activate(b);
  } catch (e) {
    app().showToastNotification(String(e));
  }
}

async function openDialog() {
  try {
    const f = await app().invokeTauri("ide_open_dialog");
    if (f) await openPath(f.path);
  } catch (e) {
    app().showToastNotification(String(e));
  }
}

/// Saves the active buffer. Returns false if the user cancelled.
async function save(b = active, saveAs = false) {
  if (!b) return false;
  let path = b.path;
  if (!path || saveAs) {
    path = await app()
      .invokeTauri("ide_save_dialog", { name: b.name })
      .catch(() => null);
    if (!path) return false;
  }
  const content = b.model.getValue();
  try {
    await app().invokeTauri("ide_save_file", { path, content });
  } catch (e) {
    app().showToastNotification(`Save failed: ${e}`);
    return false;
  }
  reportRewrites(b);
  b.path = path;
  b.name = path.split("/").pop();
  b.savedVersion = b.model.getAlternativeVersionId();
  b.dirty = false;
  b.base = fingerprint(content);
  const lang = await app()
    .invokeTauri("ide_language_for", { name: b.name, content })
    .catch(() => b.language);
  if (lang && lang !== "plaintext" && lang !== b.language) setLanguage(b, lang);
  renderTabs();
  persist();
  runDiagnostics(b, true);
  app().showToastNotification(`Saved ${b.name}`);
  return true;
}

// --- diagnostics -------------------------------------------------------------------------

function scheduleDiagnostics(b) {
  clearTimeout(diagTimer);
  diagTimer = setTimeout(() => runDiagnostics(b, false), 500);
}

async function runDiagnostics(b, deep) {
  if (!b || b.model.isDisposed()) return;
  const version = b.model.getAlternativeVersionId();
  const d = await app()
    .invokeTauri("ide_diagnostics", { name: b.name, language: b.language, content: b.model.getValue(), deep })
    .catch(() => null);
  if (!d || b.model.isDisposed() || b.model.getAlternativeVersionId() !== version) return;
  monaco.editor.setModelMarkers(
    b.model,
    "hermes",
    d.issues.map((i) => ({
      severity: monaco.MarkerSeverity.Error,
      message: i.message,
      startLineNumber: i.line,
      startColumn: i.column,
      endLineNumber: i.end_line,
      endColumn: Math.max(i.end_column, i.column + 1),
    })),
  );
  const status = $("code-status");
  if (b === active && status) {
    status.textContent = d.issues.length
      ? `${d.issues.length} syntax problem${d.issues.length === 1 ? "" : "s"}`
      : d.language
        ? "No syntax errors"
        : "";
    status.classList.toggle("bad", d.issues.length > 0);
  }
}

// --- selection scope ---------------------------------------------------------------------

function currentSelectionLines() {
  const sel = editor && editor.getSelection();
  if (!sel || sel.isEmpty()) return null;
  let end = sel.endLineNumber;
  // A selection that ends at column 1 of the next line doesn't include that line.
  if (sel.endColumn === 1 && end > sel.startLineNumber) end -= 1;
  return [sel.startLineNumber, end];
}

function updateScope() {
  const lines = currentSelectionLines();
  const toggle = $("code-scope-toggle");
  const label = $("code-scope-label");
  const row = $("code-scope-row");
  if (!lines) {
    row.classList.add("disabled");
    toggle.checked = false;
    toggle.disabled = true;
    label.textContent = "Select lines to limit changes to them";
    return;
  }
  if (toggle.disabled) toggle.checked = true;
  toggle.disabled = false;
  row.classList.remove("disabled");
  label.textContent =
    lines[0] === lines[1] ? `Only change line ${lines[0]}` : `Only change lines ${lines[0]}–${lines[1]}`;
}

// --- AI-written regions (to learn from the user's rewrites) ------------------------------

function lineCount(text) {
  if (!text) return 0;
  const n = text.split("\n").length;
  return text.endsWith("\n") ? n - 1 : n;
}

/// Marks the lines each accepted change produced, so a later rewrite can be noticed.
function trackAccepted(b, hunks, accepted) {
  let delta = 0;
  const decorations = [];
  const texts = [];
  [...hunks]
    .sort((a, c) => a.start_line - c.start_line)
    .forEach((h) => {
      const removed = h.end_line >= h.start_line ? h.end_line - h.start_line + 1 : 0;
      const added = lineCount(h.new_text);
      if (accepted.includes(h.index) && added > 0) {
        const start = h.start_line + delta;
        decorations.push({
          range: new monaco.Range(
            start,
            1,
            start + added - 1,
            b.model.getLineMaxColumn(Math.min(start + added - 1, b.model.getLineCount())),
          ),
          options: {
            isWholeLine: true,
            className: "hermes-ai-line",
            linesDecorationsClassName: "toby-ai-gutter",
            stickiness: monaco.editor.TrackedRangeStickiness.AlwaysGrowsWhenTypingAtEdges,
            hoverMessage: { value: "Written by Toby Bot" },
          },
        });
        texts.push(h.new_text.replace(/\n$/, ""));
      }
      if (accepted.includes(h.index)) delta += added - removed;
    });
  const ids = b.model.deltaDecorations([], decorations);
  ids.forEach((id, i) => b.tracked.push({ id, text: texts[i] }));
}

function reportRewrites(b) {
  if (!b.tracked.length || app().isIncognito()) {
    b.tracked = [];
    return;
  }
  for (const t of b.tracked) {
    const range = b.model.getDecorationRange(t.id);
    const now = range
      ? b.model.getValueInRange(
          new monaco.Range(
            range.startLineNumber,
            1,
            range.endLineNumber,
            b.model.getLineMaxColumn(range.endLineNumber),
          ),
        )
      : "";
    if (now.trim() !== t.text.trim()) {
      app()
        .invokeTauri("ide_record_rewrite", { name: b.name, language: b.language, proposed: t.text, userVersion: now })
        .catch(() => {});
    }
  }
  b.model.deltaDecorations(
    b.tracked.map((t) => t.id),
    [],
  );
  b.tracked = [];
}

// --- assistant thread --------------------------------------------------------------------

function bubble(role, text) {
  const div = document.createElement("div");
  div.className = `code-msg ${role}`;
  const body = document.createElement("div");
  body.className = "code-msg-body";
  if (role === "assistant") app().renderFormattedContent(body, text);
  else body.textContent = text;
  div.appendChild(body);
  return div;
}

function renderThread() {
  const host = $("code-thread");
  host.innerHTML = "";
  const intro = bubble(
    "assistant",
    active
      ? "Tell me what to fix or change. I'll find the exact lines and show each change for you to accept or reject. Select lines first to keep changes inside them."
      : "Open a file or paste a script into a new tab, then tell me what to fix.",
  );
  intro.classList.add("intro");
  host.appendChild(intro);
  if (!active) return;
  active.thread.forEach((m) => {
    const el = bubble(m.role, m.content);
    if (m.tools && m.tools.length) el.insertBefore(app().renderToolSummary(m.tools), el.firstChild);
    host.appendChild(el);
  });
  host.scrollTop = host.scrollHeight;
}

function setBusy(on) {
  $("code-send-btn").hidden = on;
  $("code-stop-ai-btn").hidden = !on;
  $("code-input").disabled = on;
  if (editor) editor.updateOptions({ readOnly: on });
}

async function send(text) {
  text = (text || "").trim();
  if (!text || busy) return;
  await ensureStarted();
  if (!active) newBuffer();
  const b = active;
  const scope = $("code-scope-toggle").checked ? currentSelectionLines() : null;
  const turnId = `ide_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
  busy = { turnId, bufferId: b.id };
  $("code-input").value = "";
  setBusy(true);

  b.thread.push({ role: "user", content: scope ? `${text}\n(lines ${scope[0]}–${scope[1]})` : text });
  renderThread();
  const host = $("code-thread");
  const pending = bubble("assistant", "");
  pending.classList.add("pending");
  const tools = document.createElement("div");
  tools.className = "tool-trace";
  const status = document.createElement("div");
  status.className = "code-phase";
  status.textContent = "Reading the file…";
  const body = pending.querySelector(".code-msg-body");
  pending.insertBefore(tools, body);
  pending.insertBefore(status, body);
  host.appendChild(pending);
  host.scrollTop = host.scrollHeight;

  let streamed = "";
  const rows = new Map();
  const ev = window.__TAURI__.event;
  const mine = (e) => e.payload?.turn === turnId;
  const unlisten = await Promise.all([
    ev.listen("ai-chunk", (e) => {
      if (!mine(e)) return;
      streamed += e.payload.text || "";
      body.textContent = streamed;
      status.textContent = "Writing…";
      host.scrollTop = host.scrollHeight;
    }),
    ev.listen("ai-thinking", (e) => {
      if (mine(e)) status.textContent = "Thinking…";
    }),
    ev.listen("agent-tool", (e) => {
      if (!mine(e) || !e.payload.trace) return;
      const t = e.payload.trace;
      const row = app().renderToolRow(t);
      if (rows.has(t.id)) rows.get(t.id).replaceWith(row);
      else tools.appendChild(row);
      rows.set(t.id, row);
      status.textContent =
        t.name === "propose_edits" && t.status === "running" ? "Waiting for your review…" : "Working…";
      host.scrollTop = host.scrollHeight;
    }),
    ev.listen("agent-approval", (e) => {
      if (!mine(e)) return;
      const card = app().renderApprovalCard(e.payload.request);
      (rows.get(e.payload.request.id) || tools).appendChild(card);
    }),
    ev.listen("ide-proposal", (e) => {
      if (mine(e)) openReview(e.payload);
    }),
    ev.listen("ide-proposal-closed", (e) => {
      if (review && review.id === e.payload?.id) closeReview();
    }),
  ]);

  const messages = b.thread.map((m) => ({ role: m.role, content: m.content }));
  try {
    const result = await app().invokeTauri("ide_ask", {
      request: {
        buffer: { id: b.id, name: b.name, path: b.path, language: b.language, content: b.model.getValue() },
        selection: scope,
        messages,
        model: app().getModel(),
        turn_id: turnId,
        incognito: app().isIncognito(),
      },
    });
    // The editor was read-only during the turn, so a difference can only come from the review.
    if (!b.model.isDisposed() && result.content !== b.model.getValue()) applyContent(b, result.content);
    b.thread.push({ role: "assistant", content: result.reply || "[No reply]", tools: result.tools });
  } catch (e) {
    b.thread.push({ role: "assistant", content: `Error: ${e}` });
  } finally {
    unlisten.forEach((u) => typeof u === "function" && u());
    if (review) closeReview();
    busy = null;
    setBusy(false);
    if (active === b) renderThread();
    $("code-input").focus();
  }
}

/// Replaces only the block of lines that differs, as one undo step, so the cursor, selection
/// and scroll position outside it stay put.
function applyContent(b, content) {
  const model = b.model;
  const eol = model.getEOL();
  const oldLines = model.getLinesContent();
  const newLines = content.split(/\r?\n/);
  let start = 0;
  while (start < oldLines.length && start < newLines.length && oldLines[start] === newLines[start]) start++;
  let endOld = oldLines.length - 1;
  let endNew = newLines.length - 1;
  while (endOld >= start && endNew >= start && oldLines[endOld] === newLines[endNew]) {
    endOld--;
    endNew--;
  }
  if (start > endOld && start > endNew) return;
  let range;
  let text = newLines.slice(start, endNew + 1).join(eol);
  if (endOld >= start) {
    range = new monaco.Range(start + 1, 1, endOld + 1, model.getLineMaxColumn(endOld + 1));
    if (endNew < start) {
      // Pure deletion: take a line break with the removed lines.
      range =
        endOld + 2 <= model.getLineCount()
          ? new monaco.Range(start + 1, 1, endOld + 2, 1)
          : new monaco.Range(
              Math.max(start, 1),
              start > 0 ? model.getLineMaxColumn(start) : 1,
              endOld + 1,
              model.getLineMaxColumn(endOld + 1),
            );
      text = "";
    }
  } else {
    // Pure insertion before line start+1.
    range = new monaco.Range(start + 1, 1, start + 1, 1);
    text += eol;
    if (start >= model.getLineCount()) {
      range = new monaco.Range(
        model.getLineCount(),
        model.getLineMaxColumn(model.getLineCount()),
        model.getLineCount(),
        model.getLineMaxColumn(model.getLineCount()),
      );
      text = eol + newLines.slice(start, endNew + 1).join(eol);
    }
  }
  model.pushStackElement();
  model.pushEditOperations(
    editor && editor.getModel() === model ? editor.getSelections() : [],
    [{ range, text }],
    () => null,
  );
  model.pushStackElement();
  if (model.getValue() !== content) {
    // Line-ending or edge-case mismatch: fall back to replacing everything.
    model.pushEditOperations([], [{ range: model.getFullModelRange(), text: content }], () => null);
    model.pushStackElement();
  }
}

async function stopAssistant() {
  if (!busy) return;
  await app()
    .invokeTauri("stop_response", { turnId: busy.turnId })
    .catch(() => {});
}

// --- review ------------------------------------------------------------------------------

function openReview(p) {
  const b = buffers.find((x) => x.id === p.buffer_id);
  if (!b) return;
  if (active !== b) activate(b);
  review = { ...p, decisions: Object.fromEntries(p.hunks.map((h) => [h.index, { accept: true, reason: "" }])) };

  const host = $("code-diff-host");
  host.hidden = false;
  $("code-editor-host").hidden = true;
  const wide = host.clientWidth > 900;
  diffEditor = monaco.editor.createDiffEditor(host, {
    theme: "hermes-dark",
    readOnly: true,
    originalEditable: false,
    renderSideBySide: wide,
    automaticLayout: true,
    minimap: { enabled: false },
    fontSize: 13,
    scrollBeyondLastLine: false,
  });
  review.models = [
    monaco.editor.createModel(p.original, b.language),
    monaco.editor.createModel(p.proposed, b.language),
  ];
  diffEditor.setModel({ original: review.models[0], modified: review.models[1] });
  setTimeout(() => focusHunk(p.hunks[0]), 150);
  renderReview();
}

function focusHunk(h) {
  if (!diffEditor || !h) return;
  const ed = diffEditor.getModifiedEditor();
  const line = Math.max(1, h.new_start_line);
  ed.revealLineInCenter(line);
  ed.setSelection(new monaco.Range(line, 1, Math.max(line, h.new_end_line), 1));
}

function hunkTitle(h) {
  if (h.end_line < h.start_line) return `Insert after line ${h.start_line - 1}`;
  if (!h.new_text)
    return h.start_line === h.end_line ? `Delete line ${h.start_line}` : `Delete lines ${h.start_line}–${h.end_line}`;
  return h.start_line === h.end_line ? `Line ${h.start_line}` : `Lines ${h.start_line}–${h.end_line}`;
}

function renderReview() {
  const panel = $("code-review-panel");
  panel.hidden = false;
  const n = review.hunks.length;
  const accepted = review.hunks.filter((h) => review.decisions[h.index].accept).length;
  panel.innerHTML = `
    <div class="review-head">
      <div class="review-title">Review ${n} change${n === 1 ? "" : "s"}</div>
      ${review.summary ? `<div class="review-summary"></div>` : ""}
      <div class="review-bulk">
        <button type="button" class="btn btn-sm btn-ghost" data-all="accept">Accept all</button>
        <button type="button" class="btn btn-sm btn-ghost" data-all="reject">Reject all</button>
      </div>
    </div>
    <div class="review-list"></div>
    <textarea class="review-comment" rows="2" placeholder="Anything else? (optional — Toby Bot learns from this)"></textarea>
    <div class="review-actions">
      <button type="button" class="btn btn-primary btn-sm review-submit">${accepted === n ? "Apply all" : accepted === 0 ? "Reject all changes" : `Apply ${accepted} of ${n}`}</button>
    </div>`;
  if (review.summary) panel.querySelector(".review-summary").textContent = review.summary;
  const list = panel.querySelector(".review-list");
  review.hunks.forEach((h) => {
    const d = review.decisions[h.index];
    const card = document.createElement("div");
    card.className = `review-hunk ${d.accept ? "accepted" : "rejected"}`;
    card.innerHTML = `
      <div class="review-hunk-head">
        <button type="button" class="review-hunk-title"></button>
        <span class="review-hunk-tag" title="Toby Bot copied the old code with different indentation; the change was re-indented to match the file">${h.matched === "whitespace-tolerant" ? "indentation adjusted" : ""}</span>
        <div class="seg">
          <button type="button" class="seg-btn ${d.accept ? "on" : ""}" data-v="accept">Accept</button>
          <button type="button" class="seg-btn ${d.accept ? "" : "on"}" data-v="reject">Reject</button>
        </div>
      </div>
      <input type="text" class="review-reason" placeholder="Why not? (optional — Toby Bot learns from this)" ${d.accept ? "hidden" : ""} />`;
    card.querySelector(".review-hunk-title").textContent = `${h.index}. ${hunkTitle(h)}`;
    card.querySelector(".review-hunk-title").addEventListener("click", () => focusHunk(h));
    const reason = card.querySelector(".review-reason");
    reason.value = d.reason;
    reason.addEventListener("input", () => (d.reason = reason.value));
    card.querySelectorAll(".seg-btn").forEach((btn) =>
      btn.addEventListener("click", () => {
        d.accept = btn.dataset.v === "accept";
        renderReview();
        if (!d.accept)
          setTimeout(() => $("code-review-panel").querySelectorAll(".review-reason")[h.index - 1]?.focus(), 0);
      }),
    );
    list.appendChild(card);
  });
  panel.querySelectorAll("[data-all]").forEach((btn) =>
    btn.addEventListener("click", () => {
      review.hunks.forEach((h) => (review.decisions[h.index].accept = btn.dataset.all === "accept"));
      renderReview();
    }),
  );
  const comment = panel.querySelector(".review-comment");
  comment.value = review.comment || "";
  comment.addEventListener("input", () => (review.comment = comment.value));
  panel.querySelector(".review-submit").addEventListener("click", submitReview);
}

async function submitReview() {
  if (!review) return;
  const r = review;
  const accepted = r.hunks.filter((h) => r.decisions[h.index].accept).map((h) => h.index);
  const rejected = r.hunks
    .filter((h) => !r.decisions[h.index].accept)
    .map((h) => ({ index: h.index, reason: r.decisions[h.index].reason.trim() }));
  $("code-review-panel")
    .querySelectorAll("button")
    .forEach((x) => (x.disabled = true));
  try {
    const content = await app().invokeTauri("ide_review", {
      id: r.id,
      decision: { accepted, rejected, comment: (r.comment || "").trim() },
    });
    const b = buffers.find((x) => x.id === r.buffer_id);
    if (b) {
      applyContent(b, content);
      if (!app().isIncognito()) trackAccepted(b, r.hunks, accepted);
    }
  } catch (e) {
    app().showToastNotification(String(e));
  }
  closeReview();
}

function closeReview() {
  if (diffEditor) {
    diffEditor.dispose();
    diffEditor = null;
  }
  if (review && review.models) review.models.forEach((m) => m.dispose());
  review = null;
  $("code-diff-host").hidden = true;
  $("code-diff-host").innerHTML = "";
  $("code-review-panel").hidden = true;
  $("code-editor-host").hidden = !active;
  if (editor) editor.layout();
}

// --- running -----------------------------------------------------------------------------

async function runActive() {
  if (!active || run) return;
  const b = active;
  if (b.path && b.dirty && !(await save(b))) return;
  const runId = `run_${Date.now()}`;
  run = { runId, output: "", bufferId: b.id };
  const pre = $("code-output-pre");
  pre.textContent = "";
  $("code-output").hidden = false;
  $("code-output-title").textContent = `Running ${b.name}…`;
  $("code-fix-btn").hidden = true;
  $("code-run-btn").hidden = true;
  $("code-stop-btn").hidden = false;
  editor.layout();
  try {
    await app().invokeTauri("ide_run", {
      request: { run_id: runId, name: b.name, path: b.path, language: b.language, content: b.model.getValue() },
    });
  } catch (e) {
    pre.textContent += `${e}\n`;
    finishRun(null, 0);
  }
}

function finishRun(code, ms) {
  if (!run) return;
  const failed = code !== 0;
  $("code-output-title").textContent =
    code === null ? "Stopped" : `Exited with code ${code} · ${(ms / 1000).toFixed(1)}s`;
  $("code-output").classList.toggle("failed", failed);
  $("code-fix-btn").hidden = !failed || !run.output.trim();
  $("code-run-btn").hidden = false;
  $("code-stop-btn").hidden = true;
  run.done = true;
  lastRun = run;
  run = null;
}

let lastRun = null;

function fixFromOutput() {
  if (!lastRun) return;
  const b = buffers.find((x) => x.id === lastRun.bufferId);
  if (b && b !== active) activate(b);
  const tail = lastRun.output.split("\n").slice(-60).join("\n").trim();
  send(`The script failed when I ran it. Find the cause and fix it.\n\nOutput (last lines):\n\`\`\`\n${tail}\n\`\`\``);
}

// --- setup -------------------------------------------------------------------------------

function ensureStarted() {
  starting ||= start().catch((e) => {
    starting = null;
    throw e;
  });
  return starting;
}

async function start() {
  const host = $("code-editor-host");
  try {
    monaco = await loadMonaco();
  } catch (e) {
    $("code-empty").innerHTML = "";
    const msg = document.createElement("p");
    msg.textContent = `The editor couldn't load: ${e.message || e}`;
    $("code-empty").appendChild(msg);
    throw e;
  }
  defineTheme();
  editor = monaco.editor.create(host, {
    model: null,
    theme: "hermes-dark",
    automaticLayout: true,
    fontFamily: getComputedStyle(document.documentElement).getPropertyValue("--mono").trim() || "monospace",
    fontSize: 13,
    minimap: { enabled: true, scale: 1, renderCharacters: false },
    scrollBeyondLastLine: false,
    renderWhitespace: "selection",
    tabSize: 4,
    smoothScrolling: true,
    padding: { top: 8 },
  });
  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => save());
  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyMod.Shift | monaco.KeyCode.KeyS, () => save(active, true));
  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyO, openDialog);
  editor.addCommand(monaco.KeyCode.F5, runActive);
  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyL, () => $("code-input").focus());
  editor.onDidChangeCursorSelection(updateScope);

  const select = $("code-lang-select");
  Object.entries(LANG_LABELS).forEach(([id, label]) => {
    const o = document.createElement("option");
    o.value = id;
    o.textContent = label;
    select.appendChild(o);
  });
  select.addEventListener("change", () => active && setLanguage(active, select.value));

  const ev = window.__TAURI__?.event;
  if (ev) {
    ev.listen("ide-run-output", (e) => {
      if (!run || e.payload?.run_id !== run.runId) return;
      run.output += e.payload.text;
      const pre = $("code-output-pre");
      const atBottom = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 40;
      pre.textContent += e.payload.text;
      if (atBottom) pre.scrollTop = pre.scrollHeight;
    });
    ev.listen("ide-run-exit", (e) => {
      if (run && e.payload?.run_id === run.runId) finishRun(e.payload.code, e.payload.ms || 0);
    });
  }
  restoring = true;
  try {
    await restore();
  } finally {
    restoring = false;
  }
  persist();
  if (!active) showEmpty();
}

function init() {
  $("code-new-btn").addEventListener("click", async () => {
    await ensureStarted();
    newBuffer();
  });
  $("code-open-btn").addEventListener("click", async () => {
    await ensureStarted();
    openDialog();
  });
  $("code-save-btn").addEventListener("click", () => save());
  $("code-run-btn").addEventListener("click", runActive);
  $("code-stop-btn").addEventListener("click", () => run && app().invokeTauri("ide_run_stop", { runId: run.runId }));
  $("code-fix-btn").addEventListener("click", fixFromOutput);
  $("code-output-close").addEventListener("click", () => {
    $("code-output").hidden = true;
    editor && editor.layout();
  });
  $("code-empty-new").addEventListener("click", async () => {
    await ensureStarted();
    newBuffer();
  });
  $("code-empty-open").addEventListener("click", async () => {
    await ensureStarted();
    openDialog();
  });
  $("code-stop-ai-btn").addEventListener("click", stopAssistant);
  const input = $("code-input");
  $("code-form").addEventListener("submit", (e) => {
    e.preventDefault();
    send(input.value);
  });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      send(input.value);
    }
  });
  window.addEventListener("beforeunload", persist);
}

window.tobyIde = {
  show: async () => {
    try {
      await ensureStarted();
      editor && editor.layout();
    } catch (_) {}
  },
  openPath,
  openPaths: async (paths) => {
    for (const p of paths) await openPath(p);
  },
  hasUnsaved: () => buffers.some((b) => b.dirty),
};

init();

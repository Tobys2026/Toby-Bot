// A small Markdown renderer for replies: headings, lists, tables, quotes, emphasis, inline
// code and links (fenced code blocks are handled by main.js). Replies are untrusted text,
// so every piece is put on the page as a text node, never as HTML, and links have no href:
// clicking one hands the address to `openLink`.
(() => {
  const INLINE = new RegExp(
    [
      /(`+)([\s\S]*?[^`])\1(?!`)/.source, // 1,2  code
      /\[([^\]\n]+)\]\((https?:\/\/(?:[^\s()]|\([^\s()]*\))+)\)/.source, // 3,4  link
      /\*\*(?=\S)([\s\S]*?\S)\*\*/.source, // 5  bold
      /(?<!\w)__(?=\S)([\s\S]*?\S)__(?!\w)/.source, // 6  bold
      /\*(?=[^\s*])([^*\n]*?[^\s*])\*/.source, // 7  italic
      /(?<!\w)_(?=[^\s_])([^_\n]*?[^\s_])_(?!\w)/.source, // 8  italic
      /~~(?=\S)([\s\S]*?\S)~~/.source, // 9  struck out
      /(https?:\/\/[^\s<>()`]*[^\s<>()`.,;:!?'"\]*_])/.source, // 10 bare address
    ].join("|"),
    "g",
  );

  const el = (tag, children = []) => {
    const node = document.createElement(tag);
    node.append(...children);
    return node;
  };

  function link(label, url, openLink) {
    const a = el("a", label);
    a.className = "md-link";
    a.title = url;
    a.tabIndex = 0;
    a.setAttribute("role", "link");
    a.addEventListener("click", () => openLink(url));
    a.addEventListener("keydown", (e) => e.key === "Enter" && openLink(url));
    return a;
  }

  function inline(text, openLink) {
    const out = [];
    let last = 0;
    for (const m of text.matchAll(INLINE)) {
      if (m.index > last) out.push(text.slice(last, m.index));
      last = m.index + m[0].length;
      const inner = (s) => inline(s, openLink);
      if (m[2] !== undefined) out.push(el("code", [m[2]]));
      else if (m[3] !== undefined) out.push(link(inner(m[3]), m[4], openLink));
      else if (m[5] ?? m[6]) out.push(el("strong", inner(m[5] ?? m[6])));
      else if (m[7] ?? m[8]) out.push(el("em", inner(m[7] ?? m[8])));
      else if (m[9] !== undefined) out.push(el("del", inner(m[9])));
      else out.push(link([m[10]], m[10], openLink));
    }
    if (last < text.length) out.push(text.slice(last));
    return out;
  }

  const HEADING = /^ {0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
  const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
  const QUOTE = /^ {0,3}>\s?/;
  const ITEM = /^(\s*)([-*+]|\d{1,3}[.)])\s+(.*)$/;
  const DIVIDER = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;
  const cells = (line) =>
    line
      .trim()
      .replace(/^\||\|$/g, "")
      .split("|")
      .map((c) => c.trim());
  const isTable = (lines, i) =>
    lines[i].includes("|") && (lines[i + 1] || "").includes("|") && DIVIDER.test(lines[i + 1]);
  const startsBlock = (lines, i) =>
    HEADING.test(lines[i]) || RULE.test(lines[i]) || QUOTE.test(lines[i]) || ITEM.test(lines[i]) || isTable(lines, i);

  /** Builds nested lists from the item at `i`; returns the list and the next line. */
  function list(lines, i, openLink) {
    const [, indent, marker] = lines[i].match(ITEM);
    const ordered = /\d/.test(marker);
    const node = el(ordered ? "ol" : "ul");
    if (ordered) node.start = parseInt(marker, 10);
    let item = null;
    while (i < lines.length) {
      const m = lines[i].match(ITEM);
      if (m && m[1].length > indent.length && item) {
        const [child, next] = list(lines, i, openLink);
        item.append(child);
        i = next;
      } else if (m && m[1].length === indent.length && /\d/.test(m[2]) === ordered && !RULE.test(lines[i])) {
        item = el("li", inline(m[3], openLink));
        node.append(item);
        i++;
      } else if (!m && item && lines[i].trim() && /^\s{2,}/.test(lines[i])) {
        item.append(" ", ...inline(lines[i].trim(), openLink));
        i++;
      } else if (
        !lines[i].trim() &&
        ITEM.test(lines[i + 1] || "") &&
        lines[i + 1].match(ITEM)[1].length >= indent.length
      ) {
        i++; // a blank line between items
      } else {
        break;
      }
    }
    return [node, i];
  }

  function blocks(lines, openLink) {
    const out = [];
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      let m;
      if (!line.trim()) {
        i++;
      } else if ((m = line.match(HEADING))) {
        out.push(el(`h${m[1].length}`, inline(m[2], openLink)));
        i++;
      } else if (RULE.test(line)) {
        out.push(el("hr"));
        i++;
      } else if (QUOTE.test(line)) {
        const quoted = [];
        while (i < lines.length && QUOTE.test(lines[i])) quoted.push(lines[i++].replace(QUOTE, ""));
        out.push(el("blockquote", blocks(quoted, openLink)));
      } else if (ITEM.test(line)) {
        const [node, next] = list(lines, i, openLink);
        out.push(node);
        i = next;
      } else if (isTable(lines, i)) {
        const row = (tag, text) =>
          el(
            "tr",
            cells(text).map((c) => el(tag, inline(c, openLink))),
          );
        const head = el("thead", [row("th", line)]);
        const body = el("tbody");
        for (i += 2; i < lines.length && lines[i].includes("|"); i++) body.append(row("td", lines[i]));
        const wrap = el("div", [el("table", [head, body])]);
        wrap.className = "md-table";
        out.push(wrap);
      } else {
        const text = [line];
        for (i++; i < lines.length && lines[i].trim() && !startsBlock(lines, i); i++) text.push(lines[i]);
        out.push(el("p", inline(text.join("\n"), openLink)));
      }
    }
    return out;
  }

  window.renderMarkdown = (text, openLink) => {
    const root = el("div", blocks(text.replace(/\r\n?/g, "\n").split("\n"), openLink));
    root.className = "md";
    return root;
  };
})();

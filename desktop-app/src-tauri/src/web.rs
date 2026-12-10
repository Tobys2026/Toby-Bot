//! Web search and page fetching. Only offered to the model when web access is enabled,
//! because queries and URLs leave the machine.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130 Safari/537.36";

fn client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(UA)
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .map_err(|e| e.to_string())
}

pub async fn search(query: &str) -> Result<String, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("Empty search query".into());
    }
    let searx = crate::settings::get().searxng_url.trim().trim_end_matches('/').to_string();
    let results = if searx.is_empty() {
        duckduckgo(query).await?
    } else {
        searxng(&searx, query).await?
    };
    if results.is_empty() {
        return Ok("No results.".into());
    }
    Ok(results
        .iter()
        .take(6)
        .enumerate()
        .map(|(i, (title, url, snippet))| format!("{}. {title}\n   {url}\n   {snippet}", i + 1))
        .collect::<Vec<_>>()
        .join("\n"))
}

async fn searxng(base: &str, query: &str) -> Result<Vec<(String, String, String)>, String> {
    let url = reqwest::Url::parse_with_params(&format!("{base}/search"), &[("q", query), ("format", "json")])
        .map_err(|e| format!("Bad SearXNG URL: {e}"))?;
    let val: serde_json::Value = client(15)?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("SearXNG request failed: {e}"))?
        .json()
        .await
        .map_err(|e| format!("SearXNG returned invalid JSON (is format=json enabled?): {e}"))?;
    Ok(val
        .get("results")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .map(|r| {
                    let s = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                    (s("title"), s("url"), s("content"))
                })
                .collect()
        })
        .unwrap_or_default())
}

async fn duckduckgo(query: &str) -> Result<Vec<(String, String, String)>, String> {
    let html = client(15)?
        .post("https://html.duckduckgo.com/html/")
        .form(&[("q", query)])
        .send()
        .await
        .map_err(|e| format!("Search request failed: {e}"))?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    let mut out = Vec::new();
    for block in html.split("class=\"result__a\"").skip(1) {
        let href = attr_value(block, "href=\"").unwrap_or_default();
        let title = block
            .split_once('>')
            .map(|(_, rest)| rest.split("</a>").next().unwrap_or(""))
            .unwrap_or("");
        let snippet = block
            .split_once("class=\"result__snippet\"")
            .and_then(|(_, rest)| rest.split_once('>'))
            .map(|(_, rest)| rest.split("</a>").next().unwrap_or(""))
            .unwrap_or("");
        let url = resolve_ddg_link(&decode_entities(&href));
        if url.is_empty() || url.contains("duckduckgo.com/y.js") {
            continue;
        }
        out.push((strip_tags(title), url, strip_tags(snippet)));
    }
    Ok(out)
}

fn attr_value(s: &str, prefix: &str) -> Option<String> {
    let start = s.find(prefix)? + prefix.len();
    let end = s[start..].find('"')? + start;
    Some(s[start..end].to_string())
}

fn resolve_ddg_link(href: &str) -> String {
    let full = if href.starts_with("//") {
        format!("https:{href}")
    } else {
        href.to_string()
    };
    if let Ok(url) = reqwest::Url::parse(&full) {
        if url.path().starts_with("/l/") {
            if let Some((_, target)) = url.query_pairs().find(|(k, _)| k == "uddg") {
                return target.to_string();
            }
        }
    }
    full
}

fn internal_v4(v4: Ipv4Addr) -> bool {
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1])
}

fn is_internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => internal_v4(v4),
        IpAddr::V6(v6) => {
            // IPv4-mapped (::ffff:127.0.0.1) and IPv4-compatible forms reach IPv4 hosts.
            if let Some(v4) = v6.to_ipv4_mapped().or_else(|| v6.to_ipv4()) {
                return internal_v4(v4);
            }
            v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Refuses loopback, private, link-local and other internal addresses so a prompt-injected
/// page cannot make Toby Bot probe local services (Ollama, routers, etc.). Returns the checked
/// addresses so the request can be pinned to them (a second DNS lookup could be rebound).
async fn ensure_public(url: &reqwest::Url) -> Result<Vec<SocketAddr>, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http(s) URLs can be fetched".into());
    }
    let host = url.host_str().ok_or("URL has no host")?;
    let port = url.port_or_known_default().unwrap_or(443);
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = match bare.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| format!("Could not resolve {host}: {e}"))?
            .collect(),
    };
    if addrs.is_empty() {
        return Err(format!("Could not resolve {host}"));
    }
    if addrs.iter().any(|a| is_internal(a.ip())) {
        return Err(format!("Refusing to fetch internal address {host}"));
    }
    Ok(addrs)
}

pub async fn fetch(url: &str) -> Result<String, String> {
    let mut current = reqwest::Url::parse(url.trim()).map_err(|e| format!("Invalid URL: {e}"))?;
    let mut res = None;
    // Redirects are followed manually so each hop is checked, and each request is pinned to
    // the addresses that were checked.
    for _ in 0..5 {
        let addrs = ensure_public(&current).await?;
        let mut builder = reqwest::Client::builder()
            .user_agent(UA)
            .timeout(std::time::Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none());
        if let Some(host) = current.host_str().filter(|h| h.parse::<IpAddr>().is_err() && !h.starts_with('[')) {
            builder = builder.resolve_to_addrs(host, &addrs);
        }
        let client = builder.build().map_err(|e| e.to_string())?;
        let r = client.get(current.clone()).send().await.map_err(|e| format!("Fetch failed: {e}"))?;
        if r.status().is_redirection() {
            let loc = r
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("Redirect without location")?;
            current = current.join(loc).map_err(|e| e.to_string())?;
            continue;
        }
        res = Some(r);
        break;
    }
    let res = res.ok_or("Too many redirects")?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status()));
    }
    let is_html = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.contains("html"))
        .unwrap_or(true);

    let mut body = Vec::new();
    let mut res = res;
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > 3_000_000 {
            break;
        }
    }
    let raw = String::from_utf8_lossy(&body).to_string();
    let text = if is_html { html_to_text(&raw) } else { raw };
    Ok(crate::tools::truncate(&text, 12_000))
}

fn remove_blocks(html: &str, tag: &str) -> String {
    let mut out = String::with_capacity(html.len());
    // ASCII-only lowering keeps byte offsets identical to `html`.
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut i = 0;
    while let Some(start) = lower[i..].find(&open).map(|p| p + i) {
        out.push_str(&html[i..start]);
        match lower[start..].find(&close) {
            Some(end) => i = start + end + close.len(),
            None => {
                i = html.len();
                break;
            }
        }
    }
    if i < html.len() {
        out.push_str(&html[i..]);
    }
    out
}

pub fn html_to_text(html: &str) -> String {
    let mut s = html.to_string();
    for tag in ["script", "style", "noscript", "svg", "nav", "footer", "header", "form"] {
        s = remove_blocks(&s, tag);
    }
    // Keep some structure: block-level tags become newlines.
    for tag in [
        "</p>",
        "<br",
        "</div>",
        "</li>",
        "</h1>",
        "</h2>",
        "</h3>",
        "</h4>",
        "</tr>",
        "</section>",
        "</article>",
    ] {
        s = s.replace(tag, &format!("\n{tag}"));
        s = s.replace(&tag.to_uppercase(), &format!("\n{tag}"));
    }
    // strip_tags already decodes entities; decoding twice would turn "&amp;lt;" into "<".
    let text = strip_tags(&s);
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank += 1;
            if blank == 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank = 0;
            out.push_str(&line);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

pub fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode_entities(out.trim())
}

pub fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&rsquo;", "'")
        .replace("&lsquo;", "'")
        .replace("&ldquo;", "\"")
        .replace("&rdquo;", "\"")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
        .replace("&amp;", "&")
}

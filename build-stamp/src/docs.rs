// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

//! Renders the single Markdown documentation source (`site/src/content/docs/`) into
//! self-contained static offline HTML for the Debian package and validates internal links.

use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd, html};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Top-level `<h2>` heading collected from a documentation page for sidebar sub-navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocHeading {
    pub id: String,
    pub text: String,
}

/// Parsed Markdown documentation page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocPage {
    pub slug: String,
    pub rel_md_path: PathBuf,
    pub title: String,
    pub description: String,
    pub section: String,
    pub order: u32,
    pub body: String,
    pub anchors: Vec<String>,
    pub headings: Vec<DocHeading>,
}

struct RawLink {
    url: String,
}

/// Loads all Markdown documentation pages under `docs_root` and checks frontmatter and links.
pub fn load_docs(docs_root: &Path) -> Result<Vec<DocPage>, String> {
    if !docs_root.is_dir() {
        return Err(format!(
            "docs directory does not exist: {}",
            docs_root.display()
        ));
    }
    let mut md_files = Vec::new();
    collect_md_files(docs_root, docs_root, &mut md_files)?;
    md_files.sort();
    if md_files.is_empty() {
        return Err(format!(
            "no Markdown files found under {}",
            docs_root.display()
        ));
    }

    let mut pages = Vec::with_capacity(md_files.len());
    for rel_md_path in md_files {
        let full_path = docs_root.join(&rel_md_path);
        let raw = fs::read_to_string(&full_path)
            .map_err(|e| format!("cannot read {}: {e}", full_path.display()))?;
        pages.push(parse_page(&rel_md_path, &raw)?);
    }

    pages.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.slug.cmp(&b.slug)));
    validate_links(&pages)?;
    Ok(pages)
}

/// Renders all documentation pages under `docs_root` to static offline HTML in `output_dir`.
pub fn render_offline_html(
    docs_root: &Path,
    output_dir: &Path,
    css: &str,
) -> Result<Vec<PathBuf>, String> {
    let pages = load_docs(docs_root)?;
    fs::create_dir_all(output_dir)
        .map_err(|e| format!("cannot create {}: {e}", output_dir.display()))?;
    let css_path = output_dir.join("docs.css");
    fs::write(&css_path, css).map_err(|e| format!("cannot write {}: {e}", css_path.display()))?;

    let mut written = Vec::with_capacity(pages.len() + 1);
    written.push(css_path);

    let index_map: BTreeMap<PathBuf, &DocPage> =
        pages.iter().map(|p| (p.rel_md_path.clone(), p)).collect();

    for page in &pages {
        let out_file = page_output_path(output_dir, page);
        if let Some(parent) = out_file.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let html_doc = render_page_html(page, &pages, &index_map)?;
        fs::write(&out_file, html_doc)
            .map_err(|e| format!("cannot write {}: {e}", out_file.display()))?;
        written.push(out_file);
    }

    Ok(written)
}

fn collect_md_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("read_dir error: {e}"))?;
        let path = entry.path();
        if path.is_dir() {
            collect_md_files(root, &path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| format!("strip_prefix failed: {e}"))?;
            out.push(rel.to_path_buf());
        }
    }
    Ok(())
}

fn parse_page(rel_md_path: &Path, raw: &str) -> Result<DocPage, String> {
    let (fm, body) = split_frontmatter(raw, rel_md_path)?;
    let title = fm_value(&fm, "title", rel_md_path)?;
    let description = fm_value(&fm, "description", rel_md_path)?;
    let section = fm_value(&fm, "section", rel_md_path)?;
    if !matches!(
        section.as_str(),
        "overview" | "explanation" | "guides" | "troubleshooting" | "reference" | "faq"
    ) {
        return Err(format!(
            "{}: unknown frontmatter section '{section}'",
            rel_md_path.display()
        ));
    }
    let order_str = fm_value(&fm, "order", rel_md_path)?;
    let order: u32 = order_str.parse().map_err(|_| {
        format!(
            "{}: invalid numeric frontmatter 'order': {order_str}",
            rel_md_path.display()
        )
    })?;

    let slug = slug_from_rel_path(rel_md_path);
    let (anchors, headings) = collect_anchors_and_headings(&body, rel_md_path)?;

    Ok(DocPage {
        slug,
        rel_md_path: rel_md_path.to_path_buf(),
        title,
        description,
        section,
        order,
        body,
        anchors,
        headings,
    })
}

fn split_frontmatter(raw: &str, path: &Path) -> Result<(BTreeMap<String, String>, String), String> {
    let normalized = raw.replace("\r\n", "\n");
    let rest = normalized
        .strip_prefix("---\n")
        .ok_or_else(|| format!("{}: missing opening YAML frontmatter '---'", path.display()))?;
    let (fm_block, body) = rest
        .split_once("\n---\n")
        .ok_or_else(|| format!("{}: missing closing YAML frontmatter '---'", path.display()))?;

    let mut map = BTreeMap::new();
    for line in fm_block.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (key, val) = trimmed
            .split_once(':')
            .ok_or_else(|| format!("{}: malformed frontmatter line '{trimmed}'", path.display()))?;
        let trimmed_val = val.trim();
        let unquoted = if (trimmed_val.starts_with('"') && trimmed_val.ends_with('"')
            || trimmed_val.starts_with('\'') && trimmed_val.ends_with('\''))
            && trimmed_val.len() >= 2
        {
            trimmed_val[1..trimmed_val.len() - 1].to_owned()
        } else {
            trimmed_val.to_owned()
        };
        map.insert(key.trim().to_owned(), unquoted);
    }
    Ok((map, body.to_owned()))
}

fn fm_value(map: &BTreeMap<String, String>, key: &str, path: &Path) -> Result<String, String> {
    map.get(key)
        .filter(|v| !v.is_empty())
        .cloned()
        .ok_or_else(|| format!("{}: missing frontmatter field '{key}'", path.display()))
}

fn slug_from_rel_path(rel_md_path: &Path) -> String {
    let without_ext = rel_md_path.with_extension("");
    let s = without_ext.to_string_lossy().replace('\\', "/");
    if s == "index" {
        String::new()
    } else if let Some(prefix) = s.strip_suffix("/index") {
        prefix.to_owned()
    } else {
        s
    }
}

struct HeadingSlugger {
    seen: HashSet<String>,
}

impl HeadingSlugger {
    fn new() -> Self {
        Self {
            seen: HashSet::new(),
        }
    }

    fn reserve_explicit(&mut self, id: &str, path: &Path) -> Result<(), String> {
        if id.is_empty() {
            return Ok(());
        }
        if id == "main" {
            return Err(format!(
                "{}: HTML id 'main' collides with reserved page landmark",
                path.display()
            ));
        }
        if !self.seen.insert(id.to_owned()) {
            return Err(format!("{}: duplicate HTML id '{id}'", path.display()));
        }
        Ok(())
    }

    fn slug(&mut self, text: &str, path: &Path) -> Result<String, String> {
        let base = slugify_heading(text);
        if base.is_empty() {
            return Ok(base);
        }
        if base == "main" {
            return Err(format!(
                "{}: heading slug 'main' collides with reserved page landmark",
                path.display()
            ));
        }
        if self.seen.insert(base.clone()) {
            return Ok(base);
        }
        let mut suffix = 1usize;
        loop {
            let candidate = format!("{base}-{suffix}");
            if self.seen.insert(candidate.clone()) {
                return Ok(candidate);
            }
            suffix += 1;
        }
    }
}

fn collect_anchors_and_headings(
    body: &str,
    rel_md_path: &Path,
) -> Result<(Vec<String>, Vec<DocHeading>), String> {
    let mut anchors = Vec::new();
    let mut headings = Vec::new();
    let mut slugger = HeadingSlugger::new();

    let parser = Parser::new_ext(body, parser_options());
    let mut in_heading = false;
    let mut heading_level = pulldown_cmark::HeadingLevel::H1;
    let mut heading_text = String::new();
    let mut in_html_block = false;
    let mut html_block = String::new();
    for event in parser {
        match event {
            Event::Start(Tag::HtmlBlock) => {
                in_html_block = true;
                html_block.clear();
            }
            Event::End(TagEnd::HtmlBlock) => {
                in_html_block = false;
                let mut html_ids = Vec::new();
                extract_html_ids(&html_block, &mut |id| html_ids.push(id));
                for id in html_ids {
                    slugger.reserve_explicit(&id, rel_md_path)?;
                    anchors.push(id);
                }
                extract_html_h2_headings(&html_block, &mut headings);
                html_block.clear();
            }
            Event::Html(html) if in_html_block => {
                html_block.push_str(&html);
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let mut html_ids = Vec::new();
                extract_html_ids(&html, &mut |id| html_ids.push(id));
                for id in html_ids {
                    slugger.reserve_explicit(&id, rel_md_path)?;
                    anchors.push(id);
                }
                extract_html_h2_headings(&html, &mut headings);
            }
            Event::Start(Tag::Heading { level, .. }) => {
                in_heading = true;
                heading_level = level;
                heading_text.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                in_heading = false;
                let id = slugger.slug(&heading_text, rel_md_path)?;
                if !id.is_empty() {
                    anchors.push(id.clone());
                    let text = heading_text.trim();
                    if heading_level == pulldown_cmark::HeadingLevel::H2 && !text.is_empty() {
                        headings.push(DocHeading {
                            id,
                            text: text.to_owned(),
                        });
                    }
                }
            }
            Event::Text(t) | Event::Code(t) if in_heading => {
                heading_text.push_str(&t);
            }
            Event::SoftBreak if in_heading => {
                heading_text.push(' ');
            }
            _ => {}
        }
    }

    Ok((anchors, headings))
}

fn strip_html_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut offset = 0;
    while let Some(rel_start) = html[offset..].find("<!--") {
        let start = offset + rel_start;
        out.push_str(&html[offset..start]);
        if let Some(rel_end) = html[start + 4..].find("-->") {
            offset = start + 4 + rel_end + 3;
        } else {
            return out;
        }
    }
    out.push_str(&html[offset..]);
    out
}

fn find_tag_end(s: &str, from: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = from;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn extract_attr_id(attrs: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let q = bytes[i];
                i += 1;
                let val_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let slice = &attrs[val_start..i];
                if i < bytes.len() {
                    i += 1;
                }
                slice
            } else {
                let val_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                &attrs[val_start..i]
            };
            if name.eq_ignore_ascii_case("id") && !val.is_empty() {
                return Some(val.to_owned());
            }
        }
    }
    None
}

fn extract_html_h2_headings(html: &str, out: &mut Vec<DocHeading>) {
    let cleaned = strip_html_comments(html);
    let lower = cleaned.to_ascii_lowercase();
    let bytes = cleaned.as_bytes();
    let mut offset = 0;
    while let Some(rel_lt) = cleaned[offset..].find('<') {
        let lt = offset + rel_lt;
        let Some(&next) = bytes.get(lt + 1) else {
            break;
        };
        if !next.is_ascii_alphabetic() {
            offset = lt + 1;
            continue;
        }
        let mut name_end = lt + 2;
        while name_end < bytes.len()
            && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
        {
            name_end += 1;
        }
        let Some(open_end) = find_tag_end(&cleaned, name_end) else {
            break;
        };
        let tag_name = &lower[lt + 1..name_end];
        if tag_name != "h2" {
            offset = open_end + 1;
            continue;
        }
        let attrs = &cleaned[name_end..open_end];
        let Some(rel_close) = lower[open_end + 1..].find("</h2>") else {
            offset = open_end + 1;
            continue;
        };
        let close_start = open_end + 1 + rel_close;
        let inner = &cleaned[open_end + 1..close_start];
        if let Some(id) = extract_attr_id(attrs) {
            let decoded = decode_html_entities(&strip_html_tags(inner));
            let text = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() {
                out.push(DocHeading { id, text });
            }
        }
        offset = close_start + 5;
    }
}

fn strip_html_tags(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut offset = 0;
    while let Some(rel_lt) = s[offset..].find('<') {
        let lt = offset + rel_lt;
        out.push_str(&s[offset..lt]);
        let next = bytes.get(lt + 1).copied();
        let is_tag = next.is_some_and(|b| b.is_ascii_alphabetic() || b == b'/' || b == b'!');
        if is_tag && let Some(end) = find_tag_end(s, lt + 1) {
            offset = end + 1;
        } else {
            out.push('<');
            offset = lt + 1;
        }
    }
    out.push_str(&s[offset..]);
    out
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn extract_html_ids(html: &str, push_anchor: &mut impl FnMut(String)) {
    let cleaned = strip_html_comments(html);
    let bytes = cleaned.as_bytes();
    let mut offset = 0;
    while let Some(rel_lt) = cleaned[offset..].find('<') {
        let lt = offset + rel_lt;
        let Some(&next) = bytes.get(lt + 1) else {
            break;
        };
        if !next.is_ascii_alphabetic() {
            offset = lt + 1;
            continue;
        }
        let mut name_end = lt + 2;
        while name_end < bytes.len()
            && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
        {
            name_end += 1;
        }
        let Some(tag_end) = find_tag_end(&cleaned, name_end) else {
            break;
        };
        if let Some(id) = extract_attr_id(&cleaned[name_end..tag_end]) {
            push_anchor(id);
        }
        offset = tag_end + 1;
    }
}

/// Matches `github-slugger@2.0.0` (used by Astro's Markdown renderer): lowercase Unicode letters
/// and digits, keep `-` and `_`, convert spaces directly to `-` without collapsing punctuation
/// gaps, and drop other punctuation.
fn slugify_heading(text: &str) -> String {
    let mut out = String::new();
    for ch in text.trim().chars() {
        for lower in ch.to_lowercase() {
            if lower == ' ' {
                out.push('-');
            } else if lower.is_alphanumeric() || lower == '-' || lower == '_' {
                out.push(lower);
            }
        }
    }
    out
}

fn parser_options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

fn validate_links(pages: &[DocPage]) -> Result<(), String> {
    let by_path: BTreeMap<&Path, &DocPage> =
        pages.iter().map(|p| (p.rel_md_path.as_path(), p)).collect();

    for page in pages {
        let links = extract_links(&page.body);
        for link in links {
            let url = link.url.trim();
            if url.is_empty() {
                return Err(format!("{}: empty link URL", page.rel_md_path.display()));
            }
            if url.starts_with("http://")
                || url.starts_with("https://")
                || url.starts_with("mailto:")
            {
                continue;
            }
            if let Some(anchor) = url.strip_prefix('#') {
                if !page.anchors.iter().any(|a| a == anchor) {
                    return Err(format!(
                        "{}: dead internal anchor '#{anchor}'",
                        page.rel_md_path.display()
                    ));
                }
                continue;
            }
            let (path_part, anchor_part) = match url.split_once('#') {
                Some((p, a)) => (p, Some(a)),
                None => (url, None),
            };
            if !path_part.ends_with(".md") {
                return Err(format!(
                    "{}: internal link '{url}' must target a .md file or #anchor",
                    page.rel_md_path.display()
                ));
            }
            let target_rel = resolve_rel_path(&page.rel_md_path, path_part)?;
            let target_page = by_path.get(target_rel.as_path()).ok_or_else(|| {
                format!(
                    "{}: dead internal link '{url}' (resolved to {})",
                    page.rel_md_path.display(),
                    target_rel.display()
                )
            })?;
            if let Some(anchor) = anchor_part
                && !target_page.anchors.iter().any(|a| a == anchor)
            {
                return Err(format!(
                    "{}: dead internal anchor '#{anchor}' in link '{url}'",
                    page.rel_md_path.display()
                ));
            }
        }
    }
    Ok(())
}

fn extract_links(body: &str) -> Vec<RawLink> {
    let mut links = Vec::new();
    for event in Parser::new_ext(body, parser_options()) {
        if let Event::Start(Tag::Link { dest_url, .. }) = event {
            links.push(RawLink {
                url: dest_url.to_string(),
            });
        }
    }
    links
}

fn resolve_rel_path(from_file: &Path, target: &str) -> Result<PathBuf, String> {
    let base_dir = from_file.parent().unwrap_or_else(|| Path::new(""));
    let joined = base_dir.join(target);
    let mut stack: Vec<String> = Vec::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => stack.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(format!(
                        "{}: link '{target}' escapes docs root",
                        from_file.display()
                    ));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "{}: link '{target}' must be relative",
                    from_file.display()
                ));
            }
        }
    }
    Ok(stack.into_iter().collect())
}

fn page_output_path(output_dir: &Path, page: &DocPage) -> PathBuf {
    if page.slug.is_empty() {
        output_dir.join("index.html")
    } else {
        output_dir.join(&page.slug).join("index.html")
    }
}

fn page_depth(page: &DocPage) -> usize {
    if page.slug.is_empty() {
        0
    } else {
        page.slug.split('/').count()
    }
}

fn rel_prefix_to_root(page: &DocPage) -> String {
    "../".repeat(page_depth(page))
}

fn rel_href(from: &DocPage, to: &DocPage, anchor: Option<&str>) -> String {
    let prefix = rel_prefix_to_root(from);
    let target = if to.slug.is_empty() {
        format!("{prefix}index.html")
    } else {
        format!("{prefix}{}/index.html", to.slug)
    };
    match anchor {
        Some(a) if !a.is_empty() => format!("{target}#{a}"),
        _ => target,
    }
}

fn render_page_html(
    page: &DocPage,
    all_pages: &[DocPage],
    index_map: &BTreeMap<PathBuf, &DocPage>,
) -> Result<String, String> {
    let body_html = render_markdown_body(page, index_map)?;
    let css_href = format!("{}docs.css", rel_prefix_to_root(page));
    let home_href = format!("{}index.html", rel_prefix_to_root(page));
    let nav_html = render_sidebar_nav(page, all_pages);
    let escaped_title = escape_html(&page.title);
    let html_title = if page.slug.is_empty() {
        escaped_title.clone()
    } else {
        format!("{escaped_title} — Kestic Handbook")
    };

    Ok(format!(
        "<!doctype html>\n\
<html lang=\"en\">\n\
<head>\n\
  <meta charset=\"utf-8\" />\n\
  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n\
  <title>{html_title}</title>\n\
  <meta name=\"description\" content=\"{description}\" />\n\
  <link rel=\"stylesheet\" href=\"{css_href}\" />\n\
</head>\n\
<body>\n\
  <a class=\"skip-link\" href=\"#main\">Skip to content</a>\n\
  <header class=\"topbar\">\n\
    <a class=\"brand\" href=\"{home_href}\">Kestic Handbook</a>\n\
  </header>\n\
  <div class=\"layout\">\n\
    <nav class=\"sidebar\" aria-label=\"Handbook navigation\">\n\
      <details class=\"sidebar-drawer\" open>\n\
        <summary class=\"sidebar-toggle\">Handbook navigation</summary>\n\
        <div class=\"sidebar-groups\">\n\
          {nav_html}\n\
        </div>\n\
      </details>\n\
    </nav>\n\
    <main id=\"main\" class=\"content\">\n\
      <article>\n\
        <h1>{escaped_title}</h1>\n\
        {body_html}\n\
      </article>\n\
    </main>\n\
  </div>\n\
  <footer class=\"docs-footer\">\n\
    <p>\n\
      Kestic Handbook · Licensed under\n\
      <a href=\"https://creativecommons.org/licenses/by-sa/4.0/\">CC-BY-SA-4.0</a>\n\
      · <a href=\"https://github.com/Swissbite/kestic\">Kestic on GitHub</a>\n\
      · <a href=\"https://github.com/Swissbite/kestic/issues\">Report an issue</a>\n\
    </p>\n\
  </footer>\n\
</body>\n\
</html>\n",
        description = escape_html(&page.description),
    ))
}

fn render_markdown_body(
    page: &DocPage,
    index_map: &BTreeMap<PathBuf, &DocPage>,
) -> Result<String, String> {
    let mut heading_text = String::new();
    let mut heading_events: Vec<Event<'_>> = Vec::new();
    let mut in_heading = false;
    let mut heading_level = pulldown_cmark::HeadingLevel::H1;
    let mut events: Vec<Event<'_>> = Vec::new();
    let mut slugger = HeadingSlugger::new();
    let mut in_html_block = false;
    let mut html_block = String::new();

    for event in Parser::new_ext(&page.body, parser_options()) {
        match event {
            Event::Start(Tag::HtmlBlock) => {
                in_html_block = true;
                html_block.clear();
                events.push(Event::Start(Tag::HtmlBlock));
            }
            Event::End(TagEnd::HtmlBlock) => {
                in_html_block = false;
                let mut html_ids = Vec::new();
                extract_html_ids(&html_block, &mut |id| html_ids.push(id));
                for id in html_ids {
                    slugger.reserve_explicit(&id, &page.rel_md_path)?;
                }
                html_block.clear();
                events.push(Event::End(TagEnd::HtmlBlock));
            }
            Event::Html(html_frag) if in_html_block => {
                html_block.push_str(&html_frag);
                events.push(Event::Html(html_frag));
            }
            Event::Html(html_frag) => {
                let mut html_ids = Vec::new();
                extract_html_ids(&html_frag, &mut |id| html_ids.push(id));
                for id in html_ids {
                    slugger.reserve_explicit(&id, &page.rel_md_path)?;
                }
                if in_heading {
                    heading_events.push(Event::Html(html_frag));
                } else {
                    events.push(Event::Html(html_frag));
                }
            }
            Event::InlineHtml(html_frag) => {
                let mut html_ids = Vec::new();
                extract_html_ids(&html_frag, &mut |id| html_ids.push(id));
                for id in html_ids {
                    slugger.reserve_explicit(&id, &page.rel_md_path)?;
                }
                if in_heading {
                    heading_events.push(Event::InlineHtml(html_frag));
                } else {
                    events.push(Event::InlineHtml(html_frag));
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                in_heading = true;
                heading_level = level;
                heading_text.clear();
                heading_events.clear();
            }
            Event::End(TagEnd::Heading(_)) if in_heading => {
                in_heading = false;
                let id = slugger.slug(&heading_text, &page.rel_md_path)?;
                let tag = match heading_level {
                    pulldown_cmark::HeadingLevel::H1 => "h1",
                    pulldown_cmark::HeadingLevel::H2 => "h2",
                    pulldown_cmark::HeadingLevel::H3 => "h3",
                    pulldown_cmark::HeadingLevel::H4 => "h4",
                    pulldown_cmark::HeadingLevel::H5 => "h5",
                    pulldown_cmark::HeadingLevel::H6 => "h6",
                };
                let mut inner_html = String::new();
                html::push_html(&mut inner_html, heading_events.drain(..));
                let id_attr = if id.is_empty() {
                    String::new()
                } else {
                    format!(" id=\"{}\"", escape_html(&id))
                };
                events.push(Event::Html(CowStr::from(format!(
                    "<{tag}{id_attr}>{inner_html}</{tag}>\n"
                ))));
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let rewritten = rewrite_url(page, dest_url.as_ref(), index_map)?;
                let start = Event::Start(Tag::Link {
                    link_type,
                    dest_url: CowStr::from(rewritten),
                    title,
                    id,
                });
                if in_heading {
                    heading_events.push(start);
                } else {
                    events.push(start);
                }
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))) => {
                events.push(Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))));
            }
            other => {
                if in_heading {
                    match &other {
                        Event::Text(t) | Event::Code(t) => heading_text.push_str(t),
                        Event::SoftBreak => heading_text.push(' '),
                        _ => {}
                    }
                    heading_events.push(other);
                } else {
                    events.push(other);
                }
            }
        }
    }

    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    Ok(out)
}

fn rewrite_url(
    from: &DocPage,
    url: &str,
    index_map: &BTreeMap<PathBuf, &DocPage>,
) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with('#')
    {
        return Ok(trimmed.to_owned());
    }
    let (path_part, anchor_part) = match trimmed.split_once('#') {
        Some((p, a)) => (p, Some(a)),
        None => (trimmed, None),
    };
    let target_rel = resolve_rel_path(&from.rel_md_path, path_part)?;
    let target_page = index_map.get(&target_rel).ok_or_else(|| {
        format!(
            "{}: unresolved link '{trimmed}'",
            from.rel_md_path.display()
        )
    })?;
    Ok(rel_href(from, target_page, anchor_part))
}

fn render_sidebar_nav(current: &DocPage, all_pages: &[DocPage]) -> String {
    const GROUPS: [(&[&str], &str); 5] = [
        (&["overview"], "Overview"),
        (&["explanation"], "Explanation"),
        (&["guides"], "How-to guides"),
        (&["troubleshooting"], "Troubleshooting"),
        (&["reference", "faq"], "Reference & FAQ"),
    ];

    let mut html_out = String::new();
    for (keys, label) in GROUPS {
        let items: Vec<&DocPage> = all_pages
            .iter()
            .filter(|p| keys.contains(&p.section.as_str()))
            .collect();
        if items.is_empty() {
            continue;
        }
        html_out.push_str(&format!(
            "<div class=\"nav-group\"><p class=\"nav-heading\">{}</p><ul>",
            escape_html(label)
        ));
        for item in items {
            let href = rel_href(current, item, None);
            let is_current = item.slug == current.slug;
            let aria = if is_current {
                " aria-current=\"page\""
            } else {
                ""
            };
            html_out.push_str(&format!(
                "<li><a href=\"{href}\"{aria}>{}</a>",
                escape_html(&item.title),
                href = escape_html(&href)
            ));
            if is_current && !current.headings.is_empty() {
                html_out.push_str("<ul class=\"sidebar-toc\">");
                for heading in &current.headings {
                    html_out.push_str(&format!(
                        "<li><a href=\"#{id}\">{text}</a></li>",
                        id = escape_html(&heading.id),
                        text = escape_html(&heading.text),
                    ));
                }
                html_out.push_str("</ul>");
            }
            html_out.push_str("</li>");
        }
        html_out.push_str("</ul></div>");
    }
    html_out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests;

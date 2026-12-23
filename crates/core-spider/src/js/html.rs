//! HTML CSS selector & Cheerio-compatible DOM bridge (`jsp.pdfa`, `jsp.pdfh`, `jsp.pd`,
//! and Cheerio root-element accessors) backed by `scraper`.
//!
//! Supports full DrPy / Jsoup selector extensions:
//! - Chained `&&` segments (`ul.list&&li&&a&&href`)
//! - `||` fallback chains (`img&&data-original||data-src||src`, `.a&&Text||.b&&Text`)
//! - `--` exclusion clauses (`h1--span&&Text`, `.desc--script--style&&Text`)
//! - `:eq(n)` (including negative indices AND mid-selector `ul:eq(0) li`),
//!   `:lt(n)`, `:gt(n)`, `:first`, `:last`, `:even`, `:odd`, `:contains(...)`, `:containsOwn(...)`
//! - Single-segment root attributes (`href`, `src`, `title`, `alt`, `data-original`, `@attr`, `Text`, `Html`).

use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

/// Extracts a list of matching outer-HTML fragments (`drpy` `pdfa(html, parse)`).
pub fn pdfa(html: &str, parse: &str) -> Vec<String> {
    let parse = parse.trim();
    if html.trim().is_empty() || parse.is_empty() {
        return Vec::new();
    }

    // Top-level `||` fallback: return first non-empty alternative
    if parse.contains("||") {
        for alt in parse.split("||").map(str::trim).filter(|s| !s.is_empty()) {
            let res = pdfa_single(html, alt);
            if !res.is_empty() {
                return res;
            }
        }
        return Vec::new();
    }

    pdfa_single(html, parse)
}

fn pdfa_single(html: &str, parse: &str) -> Vec<String> {
    let segments: Vec<&str> = parse
        .split("&&")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        return Vec::new();
    }

    let mut current_htmls = vec![html.to_string()];
    for seg in segments {
        let mut next_htmls = Vec::new();
        for chunk in &current_htmls {
            let matches = select_fragment_elements(chunk, seg);
            next_htmls.extend(matches);
        }
        current_htmls = next_htmls;
        if current_htmls.is_empty() {
            break;
        }
    }

    current_htmls
}

/// Extracts a single text or attribute value (`drpy` `pdfh(html, parse)`).
pub fn pdfh(html: &str, parse: &str) -> String {
    let parse = parse.trim();
    if html.trim().is_empty() || parse.is_empty() {
        return String::new();
    }

    if parse.contains("||") {
        let raw_alts: Vec<&str> = parse
            .split("||")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if raw_alts.len() > 1 {
            // Check whether subsequent branches are shorthand attribute fallbacks inheriting
            // the selector prefix from branch 0, e.g. `img&&data-original||data-src||src`.
            let inherited_prefix = raw_alts[0]
                .rsplit_once("&&")
                .map(|(prefix, _)| prefix.trim());
            let all_tail_bare_extractors = inherited_prefix.is_some()
                && raw_alts[1..]
                    .iter()
                    .all(|alt| !alt.contains("&&") && looks_like_extractor_token(alt));

            for (idx, alt) in raw_alts.iter().enumerate() {
                let candidate = if idx > 0 && all_tail_bare_extractors {
                    format!("{}&&{alt}", inherited_prefix.unwrap_or_default())
                } else {
                    (*alt).to_string()
                };
                let val = pdfh_single(html, &candidate);
                if !val.trim().is_empty() {
                    return val;
                }
            }
            return String::new();
        }
    }

    pdfh_single(html, parse)
}

fn pdfh_single(html: &str, parse: &str) -> String {
    let segments: Vec<&str> = parse
        .split("&&")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        return String::new();
    }

    let (selector_parts, extractor) = if segments.len() >= 2 {
        (
            &segments[..segments.len() - 1],
            segments[segments.len() - 1],
        )
    } else if looks_like_extractor_token(segments[0]) {
        (&[][..], segments[0])
    } else {
        (&segments[..], "Text")
    };

    // Split optional `--exclude` suffixes on the last selector segment (e.g., `h1--span&&Text`)
    let mut excludes: Vec<String> = Vec::new();
    let cleaned_selectors: Vec<String> = selector_parts
        .iter()
        .map(|seg| {
            let (base, ex) = split_excludes(seg);
            excludes.extend(ex);
            base
        })
        .filter(|s| !s.is_empty())
        .collect();

    let target_html = if cleaned_selectors.is_empty() {
        html.to_string()
    } else {
        let joined = cleaned_selectors.join("&&");
        let list = pdfa_single(html, &joined);
        match list.into_iter().next() {
            Some(first) => first,
            None => return String::new(),
        }
    };

    extract_from_element_html(&target_html, extractor, &excludes)
}

/// Extracts a URL via [`pdfh`] and resolves relative URLs against `base_url` (`drpy` `pd`).
pub fn pd(html: &str, parse: &str, base_url: &str) -> String {
    let raw = pdfh(html, parse);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    if trimmed.starts_with("//") {
        let scheme = Url::parse(base_url.trim())
            .ok()
            .map(|u| u.scheme().to_string())
            .unwrap_or_else(|| "https".to_string());
        return format!("{scheme}:{trimmed}");
    }
    if let Ok(base) = Url::parse(base_url.trim()) {
        if let Ok(joined) = base.join(trimmed) {
            return joined.to_string();
        }
    }
    trimmed.to_string()
}

/// Reads an attribute directly from the root element of an HTML fragment (used by Cheerio `.attr()`).
pub fn extract_root_attr(element_html: &str, attr_name: &str) -> String {
    let clean_attr = attr_name
        .trim()
        .strip_prefix('@')
        .unwrap_or(attr_name.trim());
    if clean_attr.is_empty() {
        return String::new();
    }
    let doc = Html::parse_fragment(element_html);
    let Some(el) = first_root_element(&doc) else {
        return String::new();
    };
    el.value()
        .attr(clean_attr)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Extracts trimmed text from the root element of an HTML fragment (Cheerio `.text()`).
pub fn extract_root_text(element_html: &str) -> String {
    let doc = Html::parse_fragment(element_html);
    let Some(el) = first_root_element(&doc) else {
        return doc
            .root_element()
            .text()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    };
    el.text()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Extracts inner HTML of the root element (Cheerio `.html()`).
pub fn extract_root_inner_html(element_html: &str) -> String {
    let doc = Html::parse_fragment(element_html);
    let Some(el) = first_root_element(&doc) else {
        return String::new();
    };
    el.inner_html()
}

/// Returns direct child elements of the root element, optionally filtered by a CSS selector.
pub fn element_children(element_html: &str, filter_sel: &str) -> Vec<String> {
    let doc = Html::parse_fragment(element_html);
    let Some(el) = first_root_element(&doc) else {
        return Vec::new();
    };
    let sel_opt = if filter_sel.trim().is_empty() {
        None
    } else {
        Selector::parse(filter_sel.trim()).ok()
    };
    el.children()
        .filter_map(ElementRef::wrap)
        .filter(|child| sel_opt.as_ref().map(|s| s.matches(child)).unwrap_or(true))
        .map(|child| child.html())
        .collect()
}

/// Checks whether the root element of `element_html` matches a CSS selector (Cheerio `.is()` / `.filter()`).
pub fn element_matches(element_html: &str, selector: &str) -> bool {
    let sel_str = selector.trim();
    if sel_str.is_empty() {
        return false;
    }
    let doc = Html::parse_fragment(element_html);
    let Some(el) = first_root_element(&doc) else {
        return false;
    };
    if let Some(needle) = extract_contains_arg(sel_str) {
        let text: String = el.text().collect();
        return text.contains(needle);
    }
    Selector::parse(sel_str)
        .map(|s| s.matches(&el))
        .unwrap_or(false)
}

fn first_root_element<'a>(doc: &'a Html) -> Option<ElementRef<'a>> {
    doc.root_element().children().find_map(ElementRef::wrap)
}

fn looks_like_extractor_token(token: &str) -> bool {
    let t = token.trim();
    if t.starts_with('@') || t.starts_with("data-") {
        return true;
    }
    matches!(
        t,
        "Text"
            | "text"
            | "Html"
            | "html"
            | "href"
            | "src"
            | "title"
            | "alt"
            | "style"
            | "class"
            | "id"
            | "value"
            | "name"
            | "content"
            | "poster"
            | "rel"
            | "target"
    )
}

fn split_excludes(seg: &str) -> (String, Vec<String>) {
    if !seg.contains("--") {
        return (seg.trim().to_string(), Vec::new());
    }
    let mut parts = seg.split("--");
    let base = parts.next().unwrap_or("").trim().to_string();
    let excludes: Vec<String> = parts
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    (base, excludes)
}

fn select_fragment_elements(chunk: &str, segment: &str) -> Vec<String> {
    let (clean_seg, _excludes) = split_excludes(segment);
    let clean_seg = clean_seg.trim();
    if clean_seg.is_empty() {
        return Vec::new();
    }

    // Handle mid-selector pseudo operators like `ul.list:eq(0) li` or `div:contains(电影) a`
    // by splitting whitespace-separated tokens whenever an earlier token carries a Jsoup pseudo!
    if has_mid_selector_pseudo(clean_seg) {
        let parts = split_css_combinators_preserving_parens(clean_seg);
        if parts.len() > 1 {
            let mut cur = vec![chunk.to_string()];
            for part in parts {
                let mut next = Vec::new();
                for c in &cur {
                    next.extend(select_single_step(c, &part));
                }
                cur = next;
                if cur.is_empty() {
                    break;
                }
            }
            return cur;
        }
    }

    select_single_step(chunk, clean_seg)
}

fn select_single_step(chunk: &str, segment: &str) -> Vec<String> {
    let (css_raw, filters) = split_jsoup_pseudos(segment);
    let doc = Html::parse_fragment(chunk);

    let elements: Vec<ElementRef<'_>> = if css_raw.is_empty() || css_raw == "*" {
        if css_raw.is_empty() {
            doc.root_element()
                .children()
                .filter_map(ElementRef::wrap)
                .collect()
        } else {
            Selector::parse("*")
                .map(|s| doc.select(&s).collect())
                .unwrap_or_default()
        }
    } else {
        match Selector::parse(&css_raw) {
            Ok(selector) => doc.select(&selector).collect(),
            Err(_) => return Vec::new(),
        }
    };

    let mut items: Vec<(String, String, String)> = elements
        .into_iter()
        .map(|el| {
            let full_text: String = el.text().collect();
            let own_text: String = el
                .children()
                .filter_map(|c| match c.value() {
                    Node::Text(t) => Some(t.text.as_ref()),
                    _ => None,
                })
                .collect();
            (el.html(), full_text, own_text)
        })
        .collect();

    for filter in filters {
        items = apply_jsoup_filter(items, &filter);
    }

    items.into_iter().map(|(html, _, _)| html).collect()
}

fn extract_from_element_html(element_html: &str, extractor: &str, excludes: &[String]) -> String {
    let doc = Html::parse_fragment(element_html);
    let Some(el) = first_root_element(&doc) else {
        return String::new();
    };

    let exclude_selectors: Vec<Selector> = excludes
        .iter()
        .filter_map(|s| Selector::parse(s).ok())
        .collect();

    match extractor {
        "Text" | "text" => {
            if exclude_selectors.is_empty() {
                el.text()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                let mut parts = Vec::new();
                collect_text_excluding(el, &exclude_selectors, &mut parts);
                parts.join(" ")
            }
        }
        "Html" | "html" => {
            if exclude_selectors.is_empty() {
                el.inner_html()
            } else {
                render_inner_html_excluding(el, &exclude_selectors)
            }
        }
        attr => {
            let clean_attr = attr.strip_prefix('@').unwrap_or(attr);
            el.value()
                .attr(clean_attr)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        }
    }
}

fn collect_text_excluding(el: ElementRef<'_>, excludes: &[Selector], out: &mut Vec<String>) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => {
                let s = t.text.trim();
                if !s.is_empty() {
                    out.push(s.to_string());
                }
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    if !excludes.iter().any(|s| s.matches(&child_el)) {
                        collect_text_excluding(child_el, excludes, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn render_inner_html_excluding(el: ElementRef<'_>, excludes: &[Selector]) -> String {
    let mut out = String::new();
    for child in el.children() {
        match child.value() {
            Node::Text(t) => out.push_str(&t.text),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    if !excludes.iter().any(|s| s.matches(&child_el)) {
                        out.push_str(&child_el.html());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Clone)]
enum JsoupFilter {
    Eq(isize),
    Lt(usize),
    Gt(usize),
    First,
    Last,
    Even,
    Odd,
    Contains(String),
    ContainsOwn(String),
}

fn has_mid_selector_pseudo(seg: &str) -> bool {
    let pseudos = [
        ":eq(",
        ":lt(",
        ":gt(",
        ":first ",
        ":last ",
        ":even ",
        ":odd ",
        ":contains(",
        ":containsOwn(",
    ];
    for p in pseudos {
        if let Some(pos) = seg.find(p) {
            let after = &seg[pos + p.len()..];
            if p.ends_with('(') {
                if let Some(close) = after.find(')') {
                    if !after[close + 1..].trim().is_empty() {
                        return true;
                    }
                }
            } else {
                return true;
            }
        }
    }
    false
}

fn split_css_combinators_preserving_parens(seg: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;

    for ch in seg.chars() {
        if let Some(q) = in_quote {
            cur.push(ch);
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                in_quote = Some(ch);
                cur.push(ch);
            }
            '(' | '[' => {
                depth += 1;
                cur.push(ch);
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            ' ' | '\t' if depth == 0 => {
                let t = cur.trim();
                if !t.is_empty() && t != ">" {
                    parts.push(t.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let tail = cur.trim();
    if !tail.is_empty() && tail != ">" {
        parts.push(tail.to_string());
    }
    parts
}

fn extract_contains_arg(sel: &str) -> Option<&str> {
    let inner = sel
        .strip_prefix(":contains(")
        .or_else(|| sel.strip_prefix(":containsOwn("))?
        .strip_suffix(')')?;
    Some(inner.trim().trim_matches(|c| c == '"' || c == '\''))
}

fn split_jsoup_pseudos(segment: &str) -> (String, Vec<JsoupFilter>) {
    let mut s = segment.trim().to_string();
    let mut filters = Vec::new();

    loop {
        let mut matched = false;
        if let Some(stripped) = s.strip_suffix(":first") {
            filters.push(JsoupFilter::First);
            s = stripped.trim_end().to_string();
            matched = true;
        } else if let Some(stripped) = s.strip_suffix(":last") {
            filters.push(JsoupFilter::Last);
            s = stripped.trim_end().to_string();
            matched = true;
        } else if let Some(stripped) = s.strip_suffix(":even") {
            filters.push(JsoupFilter::Even);
            s = stripped.trim_end().to_string();
            matched = true;
        } else if let Some(stripped) = s.strip_suffix(":odd") {
            filters.push(JsoupFilter::Odd);
            s = stripped.trim_end().to_string();
            matched = true;
        } else if s.ends_with(')') {
            if let Some((before, rest)) = s.rsplit_once(":eq(") {
                if let Some(num_str) = rest.strip_suffix(')') {
                    if let Ok(idx) = num_str.trim().parse::<isize>() {
                        filters.push(JsoupFilter::Eq(idx));
                        s = before.trim_end().to_string();
                        matched = true;
                    }
                }
            } else if let Some((before, rest)) = s.rsplit_once(":lt(") {
                if let Some(num_str) = rest.strip_suffix(')') {
                    if let Ok(idx) = num_str.trim().parse::<usize>() {
                        filters.push(JsoupFilter::Lt(idx));
                        s = before.trim_end().to_string();
                        matched = true;
                    }
                }
            } else if let Some((before, rest)) = s.rsplit_once(":gt(") {
                if let Some(num_str) = rest.strip_suffix(')') {
                    if let Ok(idx) = num_str.trim().parse::<usize>() {
                        filters.push(JsoupFilter::Gt(idx));
                        s = before.trim_end().to_string();
                        matched = true;
                    }
                }
            } else if let Some((before, rest)) = s.rsplit_once(":containsOwn(") {
                if let Some(arg) = rest.strip_suffix(')') {
                    let needle = arg
                        .trim()
                        .trim_matches(|c| c == '"' || c == '\'')
                        .to_string();
                    filters.push(JsoupFilter::ContainsOwn(needle));
                    s = before.trim_end().to_string();
                    matched = true;
                }
            } else if let Some((before, rest)) = s.rsplit_once(":contains(") {
                if let Some(arg) = rest.strip_suffix(')') {
                    let needle = arg
                        .trim()
                        .trim_matches(|c| c == '"' || c == '\'')
                        .to_string();
                    filters.push(JsoupFilter::Contains(needle));
                    s = before.trim_end().to_string();
                    matched = true;
                }
            }
        }
        if !matched {
            break;
        }
    }

    filters.reverse();
    (s, filters)
}

fn apply_jsoup_filter(
    items: Vec<(String, String, String)>,
    filter: &JsoupFilter,
) -> Vec<(String, String, String)> {
    match filter {
        JsoupFilter::First => items.into_iter().take(1).collect(),
        JsoupFilter::Last => items.into_iter().last().into_iter().collect(),
        JsoupFilter::Even => items
            .into_iter()
            .enumerate()
            .filter(|(i, _)| i % 2 == 0)
            .map(|(_, item)| item)
            .collect(),
        JsoupFilter::Odd => items
            .into_iter()
            .enumerate()
            .filter(|(i, _)| i % 2 == 1)
            .map(|(_, item)| item)
            .collect(),
        JsoupFilter::Eq(idx) => {
            let len = items.len() as isize;
            let resolved = if *idx < 0 { len + *idx } else { *idx };
            if resolved >= 0 && (resolved as usize) < items.len() {
                vec![items[resolved as usize].clone()]
            } else {
                Vec::new()
            }
        }
        JsoupFilter::Lt(n) => items.into_iter().take(*n).collect(),
        JsoupFilter::Gt(n) => items.into_iter().skip(n + 1).collect(),
        JsoupFilter::Contains(needle) => items
            .into_iter()
            .filter(|(_, text, _)| text.contains(needle.as_str()))
            .collect(),
        JsoupFilter::ContainsOwn(needle) => items
            .into_iter()
            .filter(|(_, _, own)| own.contains(needle.as_str()))
            .collect(),
    }
}

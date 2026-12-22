//! HTML CSS selector bridge (`jsp.pdfa`, `jsp.pdfh`, `jsp.pd`) backed by `scraper`.

use scraper::{ElementRef, Html, Selector};
use url::Url;

/// Extracts a list of matching outer-HTML fragments (`drpy` `pdfa(html, parse)`).
///
/// Supports chained `&&` segments (e.g. `ul.list&&li`) and `:eq(n)` / `:lt(n)` / `:gt(n)`
/// index filters commonly used in `drpy` / CatVod JS rules.
pub fn pdfa(html: &str, parse: &str) -> Vec<String> {
    let parse = parse.trim();
    if html.trim().is_empty() || parse.is_empty() {
        return Vec::new();
    }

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
///
/// The last `&&`-separated segment may be an extractor token:
/// - `Text` -> combined trimmed text content
/// - `Html` -> inner HTML
/// - `<attr>` (e.g. `href`, `src`, `data-original`, `title`) -> attribute value
pub fn pdfh(html: &str, parse: &str) -> String {
    let parse = parse.trim();
    if html.trim().is_empty() || parse.is_empty() {
        return String::new();
    }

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
    } else if matches!(segments[0], "Text" | "text" | "Html" | "html")
        || segments[0].starts_with('@')
    {
        (&[][..], segments[0])
    } else {
        (&segments[..], "Text")
    };

    let target_html = if selector_parts.is_empty() {
        html.to_string()
    } else {
        let joined = selector_parts.join("&&");
        let list = pdfa(html, &joined);
        match list.into_iter().next() {
            Some(first) => first,
            None => return String::new(),
        }
    };

    extract_from_element_html(&target_html, extractor)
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
    if let Ok(base) = Url::parse(base_url.trim()) {
        if let Ok(joined) = base.join(trimmed) {
            return joined.to_string();
        }
    }
    trimmed.to_string()
}

fn select_fragment_elements(chunk: &str, segment: &str) -> Vec<String> {
    let (css_raw, filter) = split_index_pseudo(segment);
    let doc = Html::parse_fragment(chunk);

    // Handle bare tag/root selection when css_raw is empty or matches root fragment.
    if css_raw.is_empty() {
        let roots: Vec<String> = doc
            .root_element()
            .children()
            .filter_map(ElementRef::wrap)
            .map(|el| el.html())
            .collect();
        return apply_index_filter(roots, filter);
    }

    let Ok(selector) = Selector::parse(css_raw) else {
        return Vec::new();
    };

    let matched: Vec<String> = doc.select(&selector).map(|el| el.html()).collect();
    apply_index_filter(matched, filter)
}

fn extract_from_element_html(element_html: &str, extractor: &str) -> String {
    let doc = Html::parse_fragment(element_html);
    let root = doc
        .root_element()
        .children()
        .filter_map(ElementRef::wrap)
        .next();

    let Some(el) = root else {
        return String::new();
    };

    match extractor {
        "Text" | "text" => el
            .text()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        "Html" | "html" => el.inner_html(),
        attr => {
            let clean_attr = attr.strip_prefix('@').unwrap_or(attr);
            el.value()
                .attr(clean_attr)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        }
    }
}

#[derive(Clone, Copy)]
enum IndexFilter {
    All,
    Eq(isize),
    Lt(usize),
    Gt(usize),
}

fn split_index_pseudo(segment: &str) -> (&str, IndexFilter) {
    if let Some((before, rest)) = segment.rsplit_once(":eq(") {
        if let Some(num_str) = rest.strip_suffix(')') {
            if let Ok(idx) = num_str.trim().parse::<isize>() {
                return (before.trim(), IndexFilter::Eq(idx));
            }
        }
    }
    if let Some((before, rest)) = segment.rsplit_once(":lt(") {
        if let Some(num_str) = rest.strip_suffix(')') {
            if let Ok(idx) = num_str.trim().parse::<usize>() {
                return (before.trim(), IndexFilter::Lt(idx));
            }
        }
    }
    if let Some((before, rest)) = segment.rsplit_once(":gt(") {
        if let Some(num_str) = rest.strip_suffix(')') {
            if let Ok(idx) = num_str.trim().parse::<usize>() {
                return (before.trim(), IndexFilter::Gt(idx));
            }
        }
    }
    (segment.trim(), IndexFilter::All)
}

fn apply_index_filter(items: Vec<String>, filter: IndexFilter) -> Vec<String> {
    match filter {
        IndexFilter::All => items,
        IndexFilter::Eq(idx) => {
            let len = items.len() as isize;
            let resolved = if idx < 0 { len + idx } else { idx };
            if resolved >= 0 && (resolved as usize) < items.len() {
                vec![items[resolved as usize].clone()]
            } else {
                Vec::new()
            }
        }
        IndexFilter::Lt(n) => items.into_iter().take(n).collect(),
        IndexFilter::Gt(n) => items.into_iter().skip(n + 1).collect(),
    }
}

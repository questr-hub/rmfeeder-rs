use std::cmp::Reverse;
use std::collections::HashSet;

use feed_rs::parser;
use reqwest::blocking::Client;
use roxmltree::{Document, Node};

#[derive(Debug, Clone)]
pub struct FeedSource {
    pub feed_url: String,
    pub section: Option<String>,
    /// The feed's own name as recorded in the OPML outline (its `title`/`text`
    /// attribute). This is the reader-curated label -- distinct from `section`,
    /// which is the enclosing folder. Preferred over the feed document's title
    /// because it is what the user actually sees in their reader.
    pub title: Option<String>,
}

/// A feed document's entry links plus the feed's own advertised title.
#[derive(Debug, Clone)]
pub struct FetchedFeed {
    pub title: Option<String>,
    pub links: Vec<String>,
}

pub fn load_opml_feed_urls(path: &str) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    Ok(load_opml_feed_sources(path)?
        .into_iter()
        .map(|source| source.feed_url)
        .collect())
}

pub fn load_opml_feed_sources(path: &str) -> Result<Vec<FeedSource>, Box<dyn std::error::Error>> {
    let content = std::fs::read_to_string(path)?;
    let doc = Document::parse(&content)?;

    let mut seen_feed_urls = HashSet::new();
    let mut sources = Vec::new();

    let root = doc.root_element();
    collect_sources(root, None, &mut seen_feed_urls, &mut sources);

    Ok(sources)
}

fn collect_sources(
    node: Node<'_, '_>,
    current_section: Option<&str>,
    seen_feed_urls: &mut HashSet<String>,
    sources: &mut Vec<FeedSource>,
) {
    if !node.has_tag_name("outline") {
        for child in node.children().filter(|child| child.is_element()) {
            collect_sources(child, current_section, seen_feed_urls, sources);
        }
        return;
    }

    // One label serves two roles depending on the outline: on a feed outline
    // (one carrying xmlUrl) it is the feed's own name; on a container outline it
    // is the folder name that becomes the TOC section for everything beneath it.
    let outline_label = node
        .attribute("title")
        .or_else(|| node.attribute("text"))
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(feed_url) = node.attribute("xmlUrl").map(str::trim)
        && !feed_url.is_empty()
        && seen_feed_urls.insert(feed_url.to_string())
    {
        sources.push(FeedSource {
            feed_url: feed_url.to_string(),
            section: current_section.map(ToString::to_string),
            title: outline_label.map(ToString::to_string),
        });
    }

    let next_section = if node.attribute("xmlUrl").is_some() {
        current_section
    } else {
        outline_label.or(current_section)
    };

    for child in node.children().filter(|child| child.is_element()) {
        collect_sources(child, next_section, seen_feed_urls, sources);
    }
}

pub fn fetch_feed_links(
    client: &Client,
    feed_url: &str,
    limit: usize,
) -> Result<FetchedFeed, Box<dyn std::error::Error>> {
    let res = client.get(feed_url).send()?.error_for_status()?;
    let bytes = res.bytes()?;
    let feed = parser::parse(bytes.as_ref())?;

    let title = feed_document_title(&feed);

    let mut entries = feed.entries;
    entries.sort_by_key(|entry| Reverse(entry_timestamp(entry)));

    let mut links = Vec::new();
    for entry in entries.into_iter().take(limit) {
        if let Some(link) = pick_entry_link(&entry) {
            links.push(link);
        }
    }

    Ok(FetchedFeed { title, links })
}

/// The title the feed document advertises for itself, reduced to plain text and
/// normalised so a feed that declares an empty or whitespace-only title is
/// treated as having none.
///
/// Atom permits `<title type="html">`, in which case `content` legitimately holds
/// markup and character references. That string is later HTML-escaped for
/// display, so passing it through untouched would surface a literal
/// `Feed: Ars Technica &#8212; All content` in the bundle.
fn feed_document_title(feed: &feed_rs::model::Feed) -> Option<String> {
    let text = feed.title.as_ref()?;
    // Compared as a string rather than against `mime::HTML` so this stays free of
    // a direct `mime` dependency; `xhtml` is the other markup form Atom allows.
    let subtype = text.content_type.subtype().as_str().to_ascii_lowercase();
    let plain = if subtype == "html" || subtype == "xhtml" {
        html_to_plain_text(&text.content)
    } else {
        text.content.clone()
    };
    let plain = plain.trim();
    (!plain.is_empty()).then(|| plain.to_string())
}

/// Strip tags and resolve character references in a feed-supplied title.
///
/// Deliberately minimal: titles are short, plain-ish strings, so this handles the
/// named entities XML predefines plus numeric references, rather than pulling a
/// full HTML parser in to sanitise one line of text.
fn html_to_plain_text(input: &str) -> String {
    let mut without_tags = String::with_capacity(input.len());
    let mut depth = 0usize;
    for ch in input.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => without_tags.push(ch),
            _ => {}
        }
    }
    decode_char_references(&without_tags)
}

fn decode_char_references(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find(';').filter(|end| *end <= 8) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix('#')
                .and_then(|number| match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse::<u32>().ok(),
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn entry_timestamp(entry: &feed_rs::model::Entry) -> i64 {
    entry
        .published
        .or(entry.updated)
        .map(|d| d.timestamp())
        .unwrap_or(0)
}

fn pick_entry_link(entry: &feed_rs::model::Entry) -> Option<String> {
    if let Some(link) = entry
        .links
        .iter()
        .find(|l| l.rel.as_deref() == Some("alternate"))
    {
        return Some(link.href.clone());
    }
    entry.links.first().map(|l| l.href.clone())
}

#[cfg(test)]
mod tests {
    use super::{decode_char_references, html_to_plain_text, load_opml_feed_sources};

    #[test]
    fn html_titles_are_reduced_to_plain_text() {
        assert_eq!(
            html_to_plain_text("Ars Technica &#8212; All content"),
            "Ars Technica — All content"
        );
        assert_eq!(html_to_plain_text("<b>Bold</b> Feed"), "Bold Feed");
        assert_eq!(html_to_plain_text("Tom &amp; Jerry"), "Tom & Jerry");
        assert_eq!(html_to_plain_text("A &#x2014; B"), "A — B");
    }

    #[test]
    fn undecodable_ampersands_survive_untouched() {
        // A bare ampersand, and a reference this minimal decoder does not know,
        // must pass through rather than eat the rest of the title.
        assert_eq!(decode_char_references("Rock & Roll"), "Rock & Roll");
        assert_eq!(decode_char_references("A &hearts; B"), "A &hearts; B");
        assert_eq!(decode_char_references("trailing &"), "trailing &");
    }

    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("rmfeeder-{name}-{nanos}.opml"))
    }

    #[test]
    fn parses_sections_and_dedupes_feed_urls() {
        let opml = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <body>
    <outline text="Tech">
      <outline text="Feed A" xmlUrl="https://example.com/a.xml"/>
      <outline text="Nested">
        <outline text="Feed B" xmlUrl="https://example.com/b.xml"/>
      </outline>
    </outline>
    <outline text="Duplicate" xmlUrl="https://example.com/a.xml"/>
    <outline text="No Section Feed" xmlUrl="https://example.com/c.xml"/>
  </body>
</opml>"#;

        let path = temp_path("sources");
        std::fs::write(&path, opml).expect("write OPML fixture");

        let sources = load_opml_feed_sources(path.to_str().expect("utf8 path"))
            .expect("parse OPML sources");

        std::fs::remove_file(&path).ok();

        assert_eq!(sources.len(), 3);
        assert_eq!(sources[0].feed_url, "https://example.com/a.xml");
        assert_eq!(sources[0].section.as_deref(), Some("Tech"));
        assert_eq!(sources[1].feed_url, "https://example.com/b.xml");
        assert_eq!(sources[1].section.as_deref(), Some("Nested"));
        assert_eq!(sources[2].feed_url, "https://example.com/c.xml");
        assert_eq!(sources[2].section, None);

        // The feed outline's own label is the feed name, kept separate from the
        // enclosing folder that drives TOC sections.
        assert_eq!(sources[0].title.as_deref(), Some("Feed A"));
        assert_eq!(sources[1].title.as_deref(), Some("Feed B"));
        assert_eq!(sources[2].title.as_deref(), Some("No Section Feed"));
    }

    #[test]
    fn reads_feed_title_from_title_attr_then_text_attr() {
        let opml = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <body>
    <outline text="News">
      <outline title="Preferred Title" text="Ignored Text" xmlUrl="https://example.com/a.xml"/>
      <outline text="Text Only" xmlUrl="https://example.com/b.xml"/>
      <outline title="   " text="  " xmlUrl="https://example.com/c.xml"/>
      <outline xmlUrl="https://example.com/d.xml"/>
    </outline>
  </body>
</opml>"#;

        let path = temp_path("titles");
        std::fs::write(&path, opml).expect("write OPML fixture");

        let sources =
            load_opml_feed_sources(path.to_str().expect("utf8 path")).expect("parse OPML sources");

        std::fs::remove_file(&path).ok();

        assert_eq!(sources.len(), 4);
        assert_eq!(sources[0].title.as_deref(), Some("Preferred Title"));
        assert_eq!(sources[1].title.as_deref(), Some("Text Only"));
        // Blank labels are dropped rather than surfacing as an empty feed name.
        assert_eq!(sources[2].title, None);
        assert_eq!(sources[3].title, None);

        // A feed outline's own label must never leak into the section of feeds
        // that follow it -- all four stay in the "News" folder.
        for source in &sources {
            assert_eq!(source.section.as_deref(), Some("News"));
        }
    }
}

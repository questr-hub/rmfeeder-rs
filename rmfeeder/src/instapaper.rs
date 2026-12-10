//! Instapaper v2 bookkeeping helper for rmfeeder.
//!
//! We integrate read-only from Instapaper's point of view (list home bookmarks
//! and fetch each one's parsed article). After the bundle build has succeeded,
//! we can move the bookmark to Archive as a "mark-as-read" operation — but
//! only if that previous call actually landed. Nothing else writes back to
//! your Instapaper account from this module.

use std::thread;
use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;

pub const TOKEN_ENV_VAR: &str = "INSTAPAPER_ACCESS_TOKEN";
pub const BASE_URL_ENV_VAR: &str = "INSTAPAPER_API_BASE";

/// API base (no trailing slash). Overridable in configuration / tests.
pub const DEFAULT_BASE_URL: &str = "https://www.instapaper.com/api/2";

/// Per-request timeout — Instapaper's `parse` endpoint can be slow on a JS-heavy
/// page, and 20s is generous without letting one stuck item hang the whole run.
const PARSE_TIMEOUT: Duration = Duration::from_secs(20);

/// Back-off before the single allowed retry of a transient-fault response (429/5xx).
const RATE_LIMIT_BACKOFF: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Deserialize)]
pub struct Bookmark {
    pub id: u64,
    /// `null` for bookmarks saved without a URL (e.g., private content); we skip those.
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub description: Option<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub image: Option<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub time: Option<i64>,
    #[allow(dead_code)]
    #[serde(default)]
    pub pubtime: Option<i64>,
    #[serde(default)]
    pub author: Option<String>,
    #[allow(dead_code)]
    #[serde(default)]
    pub tags: Vec<u64>,
}

#[derive(Debug, Deserialize)]
struct ListResponse {
    bookmarks: Vec<Bookmark>,
    #[allow(dead_code)]
    total: u32,
}

/// Parsed article returned by `GET /bookmarks/{id}/parse`. Decoded from JSON:
/// Instapaper returns the metadata extracted from the page plus the cleaned
/// body HTML in `content.body` — not bare HTML, and not a text/html body.
#[derive(Debug, Clone, Deserialize)]
pub struct ParsedBookmark {
    #[serde(default)]
    pub metadata: Option<ParsedMetadata>,
    #[serde(default)]
    pub content: ParsedContent,
}

/// Metadata section of the `/parse` response (all fields optional per docs).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ParsedMetadata {
    #[serde(default)]
    pub title: Option<String>,
    /// Author — an object `{ "name": …, "url": … }`, not a bare string.
    #[serde(default)]
    pub author: Option<ParsedAuthor>,
    #[serde(default)]
    pub description: Option<String>,
}

/// `content.body` carries the cleaned article HTML we render into the PDF.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ParsedContent {
    #[serde(default)]
    pub body: Option<String>,
}

/// Author object from `/parse` metadata; its name goes into the provenance
/// line for articles whose bookmark listing has no author.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ParsedAuthor {
    #[serde(default)]
    pub name: Option<String>,
}

/// A single request-scoped handle. Intentionally not `Clone` — each call site
/// owns its own token + HTTP client to keep the surface as small as possible.
pub struct Instapaper {
    base_url: String,
    token: String,
    http: reqwest::blocking::Client,
}

impl Instapaper {
    pub fn new(token: impl Into<String>) -> Result<Self, Box<dyn std::error::Error>> {
        Self::with_base(DEFAULT_BASE_URL, token)
    }

    pub fn with_base(
        base_url: &str,
        token: impl Into<String>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let http = reqwest::blocking::Client::builder()
            .user_agent(concat!("rmfeeder/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            token: token.into(),
            http,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    /// List bookmarks from the `home` section (items still in your inbox).
    /// Instapaper returns them newest-first; we keep that order for the bundle.
    pub fn list_home(&self, limit: usize) -> Result<Vec<Bookmark>, Box<dyn std::error::Error>> {
        let url = self.url(&format!("/bookmarks?section=home&limit={}", limit.max(1)));
        let body = self.get_with_retry(&url)?;
        Ok(serde_json::from_str::<ListResponse>(&body)?.bookmarks)
    }

    /// Fetch the parsed article for a bookmark: metadata (title / author / …)
    /// plus the cleaned body HTML in `content.body`. ~20s timeout; one retry
    /// 429 or 5xx, fail-fast on 401/403.
    pub fn parse_bookmark(
        &self,
        bookmark_id: u64,
    ) -> Result<ParsedBookmark, Box<dyn std::error::Error>> {
        let url = self.url(&format!("/bookmarks/{bookmark_id}/parse"));
        // The caller (rmfeeder's main loop) already staggers successive calls;
        // this is a single GET with its own retry policy.
        let body = self.get_with_retry(&url)?;
        Ok(serde_json::from_str::<ParsedBookmark>(&body)?)
    }

    /// Mark a bookmark as read — moves it to the archive. Only call this after
    /// the bundle build has succeeded; we deliberately keep write-back limited
    /// to this single "read → archive" move, per your instruction.
    pub fn mark_read(&self, bookmark_id: u64) -> Result<(), Box<dyn std::error::Error>> {
        let url = self.url(&format!("/bookmarks/{bookmark_id}/move"));
        #[derive(serde::Serialize)]
        struct MoveReq<'a> {
            section: &'a str,
        }
        let body = serde_json::to_string(&MoveReq { section: "archive" })?;
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()?;
        if !resp.status().is_success() {
            return Err(Self::err_from_response(resp, url.as_str()));
        }
        Ok(())
    }

    /// Issue one or two GETs on `url` and return the 200 response body as text.
    ///
    /// Status-code routing (per the v2 developer reference — never message strings):
    /// * 401/403: token/scope problem, fail fast with no retry.
    /// * 429: single retry after a backoff for per-account rate limits.
    /// * 5xx: single retry so a transient server error doesn't kill the run.
    ///
    /// Errors carry the HTTP status + a truncated response body for diagnostics;
    /// never include the bearer token in any log or error string.
    fn get_with_retry(&self, url: &str) -> Result<String, Box<dyn std::error::Error>> {
        let resp = self.build_get(url)?;

        if resp.status().is_success() {
            return resp.text().map_err(Into::into);
        }

        let status = resp.status();
        match (
            status.as_u16(),
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
        ) {
            (_, true) => Err(Self::err_from_response(resp, url)),
            (429, _) => {
                eprintln!("instapaper: rate limited ({url}), backing off {}s and retrying once", RATE_LIMIT_BACKOFF.as_secs());
                thread::sleep(RATE_LIMIT_BACKOFF);
                self.single_get(url)
            }
            (c, _) if c >= 500 => {
                eprintln!("instapaper: server error ({c}) at {url}, retrying once after backoff");
                thread::sleep(RATE_LIMIT_BACKOFF / 2);
                self.single_get(url)
            }
            _ => Err(Self::err_from_response(resp, url)),
        }
    }

    fn single_get(&self, url: &str) -> Result<String, Box<dyn std::error::Error>> {
        let resp = self.build_get(url)?;
        if !resp.status().is_success() {
            return Err(Self::err_from_response(resp, url));
        }
        resp.text().map_err(Into::into)
    }

    fn build_get(
        &self,
        url: &str,
    ) -> Result<reqwest::blocking::Response, Box<dyn std::error::Error>> {
        let resp = self
            .http
            .get(url)
            .bearer_auth(&self.token)
            .timeout(PARSE_TIMEOUT)
            .send()?;
        Ok(resp)
    }

    fn err_from_response(
        resp: reqwest::blocking::Response,
        what: &str,
    ) -> Box<dyn std::error::Error> {
        let status = resp.status();
        let body = match resp.text() {
            Ok(b) => b.chars().take(300).collect(),
            Err(_) => String::new(),
        };
        Box::from(format!(
            "instapaper::{what} failed: HTTP {status}; body={body}"
        ))
    }
}

/// A short, plain-text opening for the categoriser prompt: the first couple of
/// paragraphs (or, when the body isn't paragraph-structured, the whole body as a
/// fallback) with tags stripped and whitespace normalised. The PDF still receives
/// the full article HTML — this only feeds the summariser's context.
pub fn excerpt_opening(html: &str) -> String {
    const MAX_CHARS: usize = 900;

    let mut remaining = html;
    let mut paragraphs: Vec<String> = Vec::new();
    while let Some(start) = find_paragraph_open(remaining) {
        // Find where the opening `<p...>` tag ends.
        let after_open = match remaining[start..].find('>') {
            Some(i) => start + i,
            None => break,
        };
        if after_open == 0 {
            break;
        }
        let text_start = after_open + 1;

        // Find where this paragraph's closing `</p>` tag sits.
        let close_relative = match remaining[text_start..].find("</p>") {
            Some(i) => i,
            None => break,
        };
        let close_absolute = text_start + close_relative;
        if close_absolute <= text_start {
            break;
        }

        let inner = strip_tags_simple(&remaining[text_start..close_absolute]);
        if !inner.trim().is_empty() {
            paragraphs.push(inner.trim().to_string());
        }

        remaining = &remaining[close_absolute + 4..];
    }

    let body_text: String = if paragraphs.is_empty() {
        strip_tags_simple(html)
    } else {
        paragraphs.join(" ")
    };

    normalize_whitespace(&body_text).chars().take(MAX_CHARS).collect()
}

/// Index of the next real `<p>` paragraph open tag, i.e. `<p` immediately
/// followed by whitespace or `>` (or `</p`, though we ignore those here). This
/// deliberately does NOT match sibling tags that merely start with the same
/// letters: `<picture>`, `<pre>` — which would otherwise be misread as a
/// paragraph and break the "opening paragraphs" scan.
fn find_paragraph_open(html: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'<' && (bytes[i + 1] == b'p' || bytes[i + 1] == b'P') {
            let c = bytes[i + 2];
            if c.is_ascii_whitespace() || c == b'>' {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// Strip HTML tags from `input`. Intentionally a simple scan (not a full parser);
/// this is only used on article bodies coming back from the API, so the goal is
/// to remove markup for the summariser's context, not render the page.
fn strip_tags_simple(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match (in_tag, ch) {
            (true, '>') => {
                in_tag = false;
                out.push(' ');
            }
            (true, _) => {}
            (false, '<') => in_tag = true,
            (false, c) => out.push(c),
        }
    }
    out
}

fn normalize_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn parses_booking_json_into_bookmark() {
        let list = r#"{"bookmarks":[{"id":10,"url":"https://ex.com/a","title":"Hi","time":1,"pubtime":2,"author":"A","tags":[],"description":null,"image":null}],"total":1}"#;
        let p: ListResponse = serde_json::from_str(list).unwrap();
        assert_eq!(p.total, 1);
        let b = &p.bookmarks[0];
        assert_eq!(b.id, 10);
        assert_eq!(b.url.as_deref(), Some("https://ex.com/a"));
        assert_eq!(b.author.as_deref(), Some("A"));
    }

    #[test]
    fn parses_bookmark_without_url_or_title() {
        let b: Bookmark = serde_json::from_str(
            r#"{"id":11,"url":null,"title":null,"time":null,"pubtime":null,"author":null,"tags":[],"description":null,"image":null}"#,
        )
        .unwrap();
        assert_eq!(b.id, 11);
        assert!(b.url.is_none());
    }

    #[test]
    fn base_url_trims_trailing_slash() {
        let ip = Instapaper::with_base("https://instapaper.com/api/2/", "tok").unwrap();
        assert_eq!(ip.base_url, "https://instapaper.com/api/2");
    }

    #[test]
    fn client_construction_succeeds() {
        let _ = Instapaper::new("dummy-token").unwrap();
    }

    #[test]
    fn parses_parsed_bookmark_shape_from_docs() {
        // Matches the response envelope in instapaper.com/developers (v2 reference).
        let s = r#"{
          "metadata": {
            "title":"An Article",
            "author":{"name":"Jane Doe","url":"https://example.com/jane"},
            "pubtime":1705276800,
            "thumbnail":"https://example.com/image.jpg",
            "description":"The opening lines of the article."
          },
          "content": {
            "body":"<p>The article, as HTML.</p>",
            "images":["https://example.com/image.jpg"],
            "words":1234,
            "paywalled":false,
            "direction":"ltr"
          }
        }"#;
        let parsed: ParsedBookmark = serde_json::from_str(s).unwrap();
        let meta = parsed.metadata.unwrap();
        assert_eq!(meta.title.as_deref(), Some("An Article"));
        assert_eq!(
            meta.author.as_ref().map(|a| a.name.as_deref()),
            Some(Some("Jane Doe"))
        );
        assert!(parsed.content
            .body
            .as_deref()
            .unwrap()
            .starts_with("<p>"));
    }

    #[test]
    fn parsed_bookmark_tolerates_missing_or_null_fields() {
        let parsed: ParsedBookmark =
            serde_json::from_str(r#"{"metadata":null,"content":{"body":null}}"#).unwrap();
        assert!(parsed.metadata.is_none());
        assert!(parsed.content.body.is_none());
    }

    #[test]
    fn excerpt_opening_reads_first_two_paragraphs() {
        let html = r#"<div><p>Alpha one two three.</p><blockquote>said elsewhere</blockquote><p>Beta four five six, with enough words to confirm we did pick up the second paragraph too.</p></div>"#;
        let out = excerpt_opening(html);
        assert!(out.starts_with("Alpha one two three."));
        assert!(out.contains("Beta four five six"));
    }

    #[test]
    fn excerpt_opening_falls_back_when_no_paragraphs() {
        let html = r#"<div>First sentence without any paragraph tags. Second sentence follows right after.</div>"#;
        let out = excerpt_opening(html);
        assert!(out.contains("First sentence"));
        assert!(out.contains("Second sentence follows right after."));
    }

    #[test]
    fn excerpt_opening_strips_tags_and_collapses_whitespace() {
        let html = r#"<p>  <b>Bold</b><em>Emphasis</em>   tail </p>"#;
        let out = excerpt_opening(html);
        assert!(!out.contains('<') && !out.contains('>'));
        assert_eq!(out, "Bold Emphasis tail");
    }

    #[test]
    fn excerpt_opening_caps_length() {
        let filler: String = std::iter::repeat('a').take(5000).collect();
        let html = format!("<p>{}</p>", filler);
        let out = excerpt_opening(&html);
        assert_eq!(out.len(), 900);
    }

    #[test]
    fn excerpt_opening_handles_empty_input() {
        assert_eq!(excerpt_opening(""), "");
    }

    #[test]
    fn find_paragraph_open_rejects_pre_and_picture() {
        // `<pre>` and `<picture` must NOT be treated as a paragraph opener —
        // they merely share the "<p" prefix. A real `<p> ... </p>` still does.
        assert_eq!(find_paragraph_open("<pre>x</pre>"), None);
        assert_eq!(find_paragraph_open("<picture><source srcset=\"x\"/></picture>"), None);
        assert_eq!(find_paragraph_open("abc<p>hi</p>"), Some(3));
        assert_eq!(find_paragraph_open("<P CLASS=\"lead\">hi</P>"), Some(0));
    }

    #[test]
    fn excerpt_opening_skips_pre_blocks() {
        // A body that starts with <pre> code should fall through to the full-
        // text fallback rather than misreading the pre-content as a paragraph.
        let html = "<pre>x = 1\ny = 2</pre>";
        let out = excerpt_opening(html);
        assert!(out.contains("x = 1"));
        assert!(out.contains("y = 2"));
    }
}

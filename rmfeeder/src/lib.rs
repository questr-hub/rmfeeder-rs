pub mod categorize;
pub mod epub;
pub mod extractor;
pub mod feeds;
pub mod fetcher;
pub mod instapaper;
pub mod markdown;
pub mod multipdf;
pub mod pdf;
pub mod state;
pub mod xhtml;
pub mod youtube;

use serde::Deserialize;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Which yt-dlp auth cookie source a run should use.
///
/// A Netscape cookie *file* (`--cookies`) is preferred when set, because it
/// works on headless machines without a locally-signed-in browser; the
/// browser/profile export (`--cookies-from-browser`) remains the fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YtCookies {
    Browser(String),
    File(PathBuf),
}

impl YtCookies {
    /// Append the yt-dlp cookie-source arguments for this setting.
    pub fn apply(&self, cmd: &mut Command) {
        match self {
            YtCookies::Browser(name) => {
                cmd.arg("--cookies-from-browser").arg(name);
            }
            YtCookies::File(path) => {
                cmd.arg("--cookies").arg(path);
            }
        }
    }

    /// Short description for log lines.
    pub fn describe(&self) -> String {
        match self {
            YtCookies::Browser(name) => format!("browser:{name}"),
            YtCookies::File(path) => format!("file:{}", path.display()),
        }
    }
}

/// yt-dlp request pacing to stay under YouTube's rate limit when a run makes
/// many consecutive fetches (watch-list dump, per-video transcript grabs,
/// mark-watched). Forwarded to `fabric-ai` as the `--yt-dlp-args` value and
/// appended verbatim to direct `yt-dlp` invocations.
///
/// 2026-09-24: bumped from `1/2` to `2/5` after continued rate-limit
/// failures on the watch-list pull — the slower floor between *any* two
/// requests within a single yt-dlp call is the setting YouTube actually
/// feels.
///
/// IMPORTANT: pass to fabric-ai ONLY in the `--yt-dlp-args=<value>` equals
/// form — Go's flag parser rejects the space form when the value begins with
/// `--` (it re-parses the value as a new flag: "expected argument for flag").
pub const YT_DLP_THROTTLE_ARGS: &str = "--sleep-requests 2 --sleep-interval 5";

/// yt-dlp args for fabric's transcript fetch: the throttle above plus the
/// original-language auto-caption track. YouTube answers HTTP 429 for
/// auto-*translated* caption tracks (yt-dlp#13831), and on many videos plain
/// `en` is a translation. `.*-orig` asks for the original track in any
/// language (`en-orig`, `ar-orig`, ...), so non-English videos work too.
/// Same equals-form rule as `YT_DLP_THROTTLE_ARGS` when passed to fabric-ai.
pub const FABRIC_YT_DLP_ARGS: &str = "--sleep-requests 2 --sleep-interval 5 --sub-langs .*-orig";

/// Default seconds to wait between two consecutive watch-list videos before
/// starting the next video. A real run is a tight loop
/// (fetch video N → mark watched → fetch video N+1) and it is the *rhythm
/// between videos* that tripped YouTube — each individual call already
/// self-throttles via `YT_DLP_THROTTLE_ARGS`. Config `yt_delay` and the
/// `--delay` CLI flag can override; pick a value that leaves YouTube quiet
/// long enough for the next video's request to be indistinguishable from
/// organic traffic.
pub const YT_DELAY_DEFAULT_SECS: u64 = 20;

/// Append the YouTube pacing flags to a `yt-dlp` command.
pub fn attach_yt_throttle(cmd: &mut Command) {
    cmd.arg("--sleep-requests").arg("2").arg("--sleep-interval").arg("5");
}

/// Identifies rmfeeder to the sites it fetches from.
///
/// The contact URL must be a real project page. This previously pointed at
/// `example.com`, and that alone was enough to earn a 403 from publishers whose
/// WAF treats the placeholder domain as a bad-faith crawler -- the Seattle Times
/// feed refused it while serving the identical request under this string. The
/// version is taken from Cargo.toml so it cannot drift from the crate.
pub const USER_AGENT: &str = concat!(
    "rmfeeder/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/questr-hub/rmfeeder-rs)"
);

#[derive(Debug, Default, Deserialize)]
pub struct AppConfig {
    pub state_db_path: Option<String>,
    pub feeds_opml_path: Option<String>,
    pub urls_path: Option<String>,
    pub output_dir: Option<String>,
    pub limit: Option<usize>,
    pub delay: Option<u64>,
    pub summarize: Option<bool>,
    pub pattern: Option<String>,
    pub yt_limit: Option<usize>,
    pub yt_pattern: Option<String>,
    pub yt_delay: Option<u64>,
    pub yt_cookies_browser: Option<String>,
    /// yt-dlp `--cookies` file (Netscape format); takes precedence over
    /// `yt_cookies_browser` when set and non-empty.
    pub yt_cookies_file: Option<String>,
    pub yt_mark_watched_on_success: Option<bool>,
    pub page_size: Option<String>,
    pub categorize: Option<bool>,
    /// After a successful bundle build, email the PDF to this address via
    /// `email_helper` (a small Python sender script). Empty/unset disables the
    /// auto-email, as does `--no-email` on the command line.
    pub email_to: Option<String>,
    /// Absolute path to the sending script (default: next to the binary,
    /// `email_pdf.py`).
    pub email_helper: Option<String>,
    /// Python interpreter that runs `email_helper`. Should point at an
    /// interpreter with the packages your `email_helper` needs (for example a
    /// venv).
    pub email_python: Option<String>,
    /// Limit items pulled from Instapaper. Applied to `--instapaper`;
    /// defaults to 6 when unset. Token comes from the environment — the
    /// `INSTAPAPER_ACCESS_TOKEN` variable (see `rmfeeder::instapaper`).
    pub instapaper_limit: Option<usize>,
    /// After a successful bundle build, move included Instapaper bookmarks to
    /// the archive. Defaults to true; set false (or pass `--no-archive`) to
    /// leave Instapaper untouched — useful for test runs. Mirrors the shape of
    /// `yt_mark_watched_on_success` / `--no-mark-watched`.
    pub instapaper_archive_on_success: Option<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageSize {
    Letter,
    Rm1,
    Rm2,
    Rpp,
    RppMove,
    Scribe,
    ScribeColorsoft,
    Paperwhite,
    SupernoteA5x,
    SupernoteA5x2,
    SupernoteA6x,
    SupernoteA6x2,
    BooxGo103,
    BooxNoteAir,
    BooxNoteAir4c,
    BooxNoteAir4cColor,
    BooxNoteMax,
    A6,
    A5,
    A4,
    Ipad11,
    Ipad13,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TargetSpec {
    pub page_size: PageSize,
    pub flag: &'static str,
    pub aliases: &'static [&'static str],
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u16,
    pub description: &'static str,
}

impl PageSize {
    pub const VALUE_HINT: &'static str = "letter|rm1|rm2|rmpp|rmpp-move|scribe|scribe-colorsoft|paperwhite|supernote-a5x|supernote-a5x2|supernote-a6x|supernote-a6x2|boox-go103|boox-noteair|boox-noteair4c|boox-noteair4c-color|boox-notemax|a6|a5|a4|ipad11|ipad13";
    pub const VALUE_LIST: &'static str = "letter, rm1, rm2, rmpp, rmpp-move, scribe, scribe-colorsoft, paperwhite, supernote-a5x, supernote-a5x2, supernote-a6x, supernote-a6x2, boox-go103, boox-noteair, boox-noteair4c, boox-noteair4c-color, boox-notemax, a6, a5, a4, ipad11, ipad13";

    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_ascii_lowercase();
        Self::all_targets().iter().find_map(|spec| {
            if spec.flag == normalized || spec.aliases.iter().any(|alias| *alias == normalized) {
                Some(spec.page_size)
            } else {
                None
            }
        })
    }

    pub fn as_str(self) -> &'static str {
        self.target_spec().flag
    }

    pub fn css_size_value(self) -> String {
        match self {
            Self::Letter => "letter".to_string(),
            Self::Rm1 => "157.8mm 210.4mm".to_string(),
            Self::Rm2 => "157.8mm 210.4mm".to_string(),
            Self::Rpp => "179.6mm 239.5mm".to_string(),
            Self::RppMove => "179.6mm 239.5mm".to_string(),
            _ => {
                let spec = self.target_spec();
                css_size_from_pixels(spec.width_px, spec.height_px, spec.dpi)
            }
        }
    }

    pub fn page_override_css(self) -> String {
        let size = self.css_size_value();
        match self {
            Self::Paperwhite => format!(
                "@page {{ size: {size}; margin: 9mm; }}\n\
                 body {{ font-size: 10pt; line-height: 1.32; }}\n\
                 p {{ font-size: 1.05em; margin: 0 0 0.85em 0; }}\n\
                 h1 {{ font-size: 1.4em; }}\n\
                 .article-block > h1, .article-title {{ font-size: 1.55em; }}\n\
                 h2 {{ font-size: 1.2em; }}\n\
                 h3 {{ font-size: 1.08em; }}\n\
                 blockquote {{ margin: 0.75em 0; padding-left: 1.2em; font-size: 0.92em; line-height: 1.38; }}\n\
                 pre {{ padding: 0.55em; font-size: 0.8em; }}\n\
                 img {{ max-width: 100%; }}\n\
                 .cover-page {{ padding-top: 0.45in; padding-left: 0; }}\n\
                 .cover-title {{ font-size: 1.9em; line-height: 1.15; }}\n\
                 .cover-subtitle {{ font-size: 1.15em; line-height: 1.25; overflow-wrap: anywhere; }}\n\
                 .toc-page {{ padding-top: 0.25in; }}\n\
                 .toc-title {{ font-size: 1.8em; margin-bottom: 0.4em; }}\n\
                 .toc-list li {{ font-size: 1.05em; line-height: 1.25; margin: 0.3em 0 0.45em 0; }}\n\
                 .toc-list li.toc-section {{ margin: 0.7em 0 0.2em -1em; font-size: 0.9em; }}\n\
                 .article-source {{ overflow-wrap: anywhere; }}"
            ),
            _ => format!("@page {{ size: {size}; }}"),
        }
    }

    /// Total horizontal page margins (left + right) in points for this target.
    pub fn side_margins_pt(self) -> f64 {
        match self {
            Self::Paperwhite => 18.0 * 72.0 / 25.4,
            _ => (1.0 + 0.5) * 72.0,
        }
    }

    pub fn width_px(self) -> u32 {
        self.target_spec().width_px
    }

    pub fn height_px(self) -> u32 {
        self.target_spec().height_px
    }

    pub fn dpi(self) -> u16 {
        self.target_spec().dpi
    }

    pub fn description(self) -> &'static str {
        self.target_spec().description
    }

    pub fn all_targets() -> &'static [TargetSpec] {
        &TARGET_SPECS
    }

    fn target_spec(self) -> &'static TargetSpec {
        TARGET_SPECS
            .iter()
            .find(|spec| spec.page_size == self)
            .expect("missing target spec for page size")
    }
}

pub fn list_targets_csv() -> String {
    let mut out = String::from("flag,width,height,description\n");
    for spec in PageSize::all_targets() {
        out.push_str(&format!(
            "{},{},{},{}\n",
            spec.flag, spec.width_px, spec.height_px, spec.description
        ));
    }
    out
}

fn css_size_from_pixels(width_px: u32, height_px: u32, dpi: u16) -> String {
    let width_mm = pixels_to_mm(width_px, dpi);
    let height_mm = pixels_to_mm(height_px, dpi);
    format!("{width_mm:.3}mm {height_mm:.3}mm")
}

fn pixels_to_mm(px: u32, dpi: u16) -> f64 {
    (px as f64) * 25.4 / (dpi as f64)
}

const TARGET_SPECS: [TargetSpec; 22] = [
    TargetSpec {
        page_size: PageSize::Letter,
        flag: "letter",
        aliases: &[],
        width_px: 2550,
        height_px: 3300,
        dpi: 300,
        description: "US Letter",
    },
    TargetSpec {
        page_size: PageSize::Rm1,
        flag: "rm1",
        aliases: &["remarkable1", "remarkable-1"],
        width_px: 1404,
        height_px: 1872,
        dpi: 226,
        description: "reMarkable 1",
    },
    TargetSpec {
        page_size: PageSize::Rm2,
        flag: "rm2",
        aliases: &[],
        width_px: 1404,
        height_px: 1872,
        dpi: 226,
        description: "reMarkable 2",
    },
    TargetSpec {
        page_size: PageSize::Rpp,
        flag: "rmpp",
        aliases: &["rpp", "paperpro", "paper-pro", "remarkable-paper-pro"],
        width_px: 1620,
        height_px: 2160,
        dpi: 229,
        description: "reMarkable Paper Pro",
    },
    TargetSpec {
        page_size: PageSize::RppMove,
        flag: "rmpp-move",
        aliases: &[
            "rmppm",
            "rpp-move",
            "paperpro-move",
            "paper-pro-move",
            "remarkable-paper-pro-move",
        ],
        width_px: 1620,
        height_px: 2160,
        dpi: 229,
        description: "reMarkable Paper Pro Move",
    },
    TargetSpec {
        page_size: PageSize::Scribe,
        flag: "scribe",
        aliases: &[],
        width_px: 1860,
        height_px: 2480,
        dpi: 300,
        description: "Kindle Scribe",
    },
    TargetSpec {
        page_size: PageSize::ScribeColorsoft,
        flag: "scribe-colorsoft",
        aliases: &[],
        width_px: 1980,
        height_px: 2640,
        dpi: 300,
        description: "Kindle Scribe Colorsoft",
    },
    TargetSpec {
        page_size: PageSize::Paperwhite,
        flag: "paperwhite",
        aliases: &["kindle-paperwhite", "kpw"],
        width_px: 1264,
        height_px: 1680,
        dpi: 300,
        description: "Kindle Paperwhite",
    },
    TargetSpec {
        page_size: PageSize::SupernoteA5x,
        flag: "supernote-a5x",
        aliases: &[],
        width_px: 1920,
        height_px: 2560,
        dpi: 226,
        description: "Supernote A5X",
    },
    TargetSpec {
        page_size: PageSize::SupernoteA5x2,
        flag: "supernote-a5x2",
        aliases: &[],
        width_px: 1920,
        height_px: 2560,
        dpi: 226,
        description: "Supernote A5X2",
    },
    TargetSpec {
        page_size: PageSize::SupernoteA6x,
        flag: "supernote-a6x",
        aliases: &[],
        width_px: 1404,
        height_px: 1872,
        dpi: 226,
        description: "Supernote A6X",
    },
    TargetSpec {
        page_size: PageSize::SupernoteA6x2,
        flag: "supernote-a6x2",
        aliases: &[],
        width_px: 1404,
        height_px: 1872,
        dpi: 226,
        description: "Supernote A6X2",
    },
    TargetSpec {
        page_size: PageSize::BooxGo103,
        flag: "boox-go103",
        aliases: &[],
        width_px: 1860,
        height_px: 2480,
        dpi: 300,
        description: "Boox Go 10.3",
    },
    TargetSpec {
        page_size: PageSize::BooxNoteAir,
        flag: "boox-noteair",
        aliases: &[],
        width_px: 1860,
        height_px: 2480,
        dpi: 300,
        description: "Boox Note Air",
    },
    TargetSpec {
        page_size: PageSize::BooxNoteAir4c,
        flag: "boox-noteair4c",
        aliases: &[],
        width_px: 1860,
        height_px: 2480,
        dpi: 300,
        description: "Boox Note Air4 C",
    },
    TargetSpec {
        page_size: PageSize::BooxNoteAir4cColor,
        flag: "boox-noteair4c-color",
        aliases: &[],
        width_px: 930,
        height_px: 1240,
        dpi: 150,
        description: "Boox Note Air4 C Color Layer",
    },
    TargetSpec {
        page_size: PageSize::BooxNoteMax,
        flag: "boox-notemax",
        aliases: &[],
        width_px: 2400,
        height_px: 3200,
        dpi: 300,
        description: "Boox Note Max",
    },
    TargetSpec {
        page_size: PageSize::A6,
        flag: "a6",
        aliases: &[],
        width_px: 1240,
        height_px: 1748,
        dpi: 300,
        description: "ISO A6",
    },
    TargetSpec {
        page_size: PageSize::A5,
        flag: "a5",
        aliases: &[],
        width_px: 1748,
        height_px: 2480,
        dpi: 300,
        description: "ISO A5",
    },
    TargetSpec {
        page_size: PageSize::A4,
        flag: "a4",
        aliases: &[],
        width_px: 2480,
        height_px: 3508,
        dpi: 300,
        description: "ISO A4",
    },
    TargetSpec {
        page_size: PageSize::Ipad11,
        flag: "ipad11",
        aliases: &[],
        width_px: 1668,
        height_px: 2420,
        dpi: 264,
        description: "iPad Pro 11-inch",
    },
    TargetSpec {
        page_size: PageSize::Ipad13,
        flag: "ipad13",
        aliases: &[],
        width_px: 2064,
        height_px: 2752,
        dpi: 264,
        description: "iPad Pro 13-inch",
    },
];

pub fn load_config() -> Result<Option<AppConfig>, Box<dyn std::error::Error>> {
    let path = default_config_path();
    load_config_from_path(path.to_string_lossy().as_ref())
}

pub fn load_config_from_path(path: &str) -> Result<Option<AppConfig>, Box<dyn std::error::Error>> {
    let path = expand_tilde_path(path);
    match std::fs::read_to_string(path) {
        Ok(contents) => {
            let home = std::env::var("HOME").ok();
            Ok(Some(parse_config(&contents, home.as_deref())?))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn default_config_path() -> PathBuf {
    if let Some(dir) = default_config_dir() {
        return dir.join("rmfeeder.toml");
    }

    PathBuf::from("rmfeeder.toml")
}

pub fn default_feeds_opml_path() -> PathBuf {
    if let Some(dir) = default_config_dir() {
        return dir.join("feeds.opml");
    }

    PathBuf::from("feeds.opml")
}

pub fn default_config_dir() -> Option<PathBuf> {
    if let Ok(xdg_config_home) = std::env::var("XDG_CONFIG_HOME")
        && !xdg_config_home.trim().is_empty()
    {
        return Some(Path::new(&xdg_config_home).join("rmfeeder"));
    }

    if let Ok(home) = std::env::var("HOME") {
        return Some(Path::new(&home).join(".config").join("rmfeeder"));
    }

    None
}

/// Parses config TOML and expands a leading `~` in every path-type key, so
/// callers never see an unexpanded path.
pub fn parse_config(contents: &str, home: Option<&str>) -> Result<AppConfig, toml::de::Error> {
    let mut cfg: AppConfig = toml::from_str(contents)?;
    cfg.expand_paths(home);
    Ok(cfg)
}

impl AppConfig {
    /// The single place config paths get `~` expanded. Any new path-type key
    /// belongs in this list.
    fn expand_paths(&mut self, home: Option<&str>) {
        for path in [
            &mut self.state_db_path,
            &mut self.feeds_opml_path,
            &mut self.urls_path,
            &mut self.output_dir,
            &mut self.yt_cookies_file,
            &mut self.email_helper,
            &mut self.email_python,
        ]
        .into_iter()
        .flatten()
        {
            *path = expand_tilde_with_home(path, home)
                .to_string_lossy()
                .into_owned();
        }
    }
}

pub fn expand_tilde_path(path: &str) -> PathBuf {
    let home = std::env::var("HOME").ok();
    expand_tilde_with_home(path, home.as_deref())
}

fn expand_tilde_with_home(path: &str, home: Option<&str>) -> PathBuf {
    if let Some(home) = home {
        if path == "~" {
            return PathBuf::from(home);
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return Path::new(home).join(rest);
        }
    }
    PathBuf::from(path)
}

/// HTML preview (if you still want it)
pub fn process_url(url: &str) -> String {
    let normalized = match fetcher::normalize_url(url) {
        Ok(u) => u,
        Err(e) => return format!("Invalid URL '{}': {}", url, e),
    };

    let html = match fetcher::fetch_html(&normalized) {
        Ok(body) => body,
        Err(e) => return format!("Fetch error '{}': {}", normalized, e),
    };

    match extractor::extract_article(&html, Some(&normalized)) {
        Some(article) => article.content.to_string(),
        None => format!("Readability failed for {}", normalized),
    }
}

pub fn process_url_to_pdf(url: &str, output_path: &str) -> Result<(), Box<dyn std::error::Error>> {
    process_url_to_pdf_with_options(url, output_path, false, "summarize", PageSize::Letter)
}

pub fn process_url_to_pdf_with_options(
    url: &str,
    output_path: &str,
    summarize: bool,
    pattern: &str,
    page_size: PageSize,
) -> Result<(), Box<dyn std::error::Error>> {
    let normalized = fetcher::normalize_url(url)?;
    let html = fetcher::fetch_html(&normalized)?;

    if let Some(article) = extractor::extract_article(&html, Some(&normalized)) {
        let body_html = if summarize {
            summarize_html(article.content.as_ref(), &normalized, pattern)?
        } else {
            article.content.to_string()
        };
        pdf::generate_pdf(&article.title, &body_html, output_path, page_size)
    } else {
        Err("Readability extraction failed".into())
    }
}

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn temp_html_path(prefix: &str) -> std::path::PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};

    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let filename = format!("{prefix}_{pid}_{since_epoch}.html");
    std::env::temp_dir().join(filename)
}

pub fn summarize_html(
    content_html: &str,
    source_url: &str,
    pattern: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let summary_html = summarize_content_html(content_html, pattern)?;
    Ok(article_provenance_html(None, source_url, &summary_html))
}

/// Trim a label and treat a blank one as absent.
///
/// Origin labels reach us from OPML attributes, feed documents, and `yt-dlp`
/// metadata, any of which can be present but empty. Single-sourced so every
/// layer agrees on what "no label" means.
pub fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Render an article's provenance header: an optional origin line, then the
/// source URL, then the body.
///
/// `origin` is a `(kind, label)` pair -- `("Feed", "Krebs on Security")` or
/// `("Channel", "Sandeep Swadia")` -- so feed articles and YouTube summaries
/// share one definition of this markup instead of hand-synchronised copies. The
/// origin line is dropped entirely rather than rendered blank when the label is
/// absent, so an article never carries a dangling header.
///
/// This emits the `Source:` line itself, which is why callers that summarise
/// must go through `summarize_content_html` -- routing through `summarize_html`
/// would stack a second source line on top of this one.
pub fn article_provenance_html(
    origin: Option<(&str, &str)>,
    url: &str,
    body_html: &str,
) -> String {
    let safe_url = escape_html(url);
    let origin_html = origin
        .and_then(|(kind, label)| non_empty_trimmed(Some(label)).map(|label| (kind, label)))
        .map(|(kind, label)| {
            format!(
                "<p class=\"article-source\">{}: {}</p>\n",
                escape_html(kind),
                escape_html(label)
            )
        })
        .unwrap_or_default();
    format!(
        "{origin}<p class=\"article-source\">Source: <a href=\"{url}\">{url}</a></p>\n{body}",
        origin = origin_html,
        url = safe_url,
        body = body_html
    )
}

/// Append an origin label to an article title, e.g. `Some Article (Krebs on
/// Security)`. The suffixed title reaches both the table of contents and the
/// article heading. Shared by the feed and YouTube paths so the two cannot drift
/// into different display conventions.
pub fn title_with_origin(title: &str, label: Option<&str>) -> String {
    match non_empty_trimmed(label) {
        Some(label) => format!("{} ({})", title, label),
        None => title.to_string(),
    }
}

pub fn summarize_content_html(
    content_html: &str,
    pattern: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let summary = run_fabric(pattern, content_html)?;
    Ok(markdown::markdown_to_html(&summary))
}

fn run_fabric(pattern: &str, input: &str) -> Result<String, Box<dyn std::error::Error>> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new("fabric-ai")
        .arg("-p")
        .arg(pattern)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes())?;
    }

    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("fabric failed: {}", stderr.trim()).into());
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        PageSize, USER_AGENT, article_provenance_html, expand_tilde_with_home, list_targets_csv,
        parse_config, title_with_origin,
    };

    const HOME: &str = "/home/tester";

    #[test]
    fn fabric_yt_dlp_args_keep_the_throttle_and_ask_for_original_captions() {
        assert!(super::FABRIC_YT_DLP_ARGS.starts_with(super::YT_DLP_THROTTLE_ARGS));
        assert!(super::FABRIC_YT_DLP_ARGS.ends_with("--sub-langs .*-orig"));
        // fabric-ai splits the value on spaces, so no token may contain one.
        assert!(!super::FABRIC_YT_DLP_ARGS.contains("  "));
    }

    #[test]
    fn config_expands_tilde_in_every_path_key() {
        let cfg = parse_config(
            r#"
            state_db_path = "~/.local/share/rmfeeder/state.sqlite"
            feeds_opml_path = "~/.config/rmfeeder/feeds.opml"
            urls_path = "~/reading/urls.txt"
            output_dir = "~/reading/inbox"
            yt_cookies_file = "~/.config/rmfeeder/cookies.txt"
            email_helper = "~/bin/email_pdf.py"
            email_python = "~/venvs/gws/bin/python"
            "#,
            Some(HOME),
        )
        .unwrap();
        assert_eq!(
            cfg.state_db_path.as_deref(),
            Some("/home/tester/.local/share/rmfeeder/state.sqlite")
        );
        assert_eq!(
            cfg.feeds_opml_path.as_deref(),
            Some("/home/tester/.config/rmfeeder/feeds.opml")
        );
        assert_eq!(
            cfg.urls_path.as_deref(),
            Some("/home/tester/reading/urls.txt")
        );
        assert_eq!(
            cfg.output_dir.as_deref(),
            Some("/home/tester/reading/inbox")
        );
        assert_eq!(
            cfg.yt_cookies_file.as_deref(),
            Some("/home/tester/.config/rmfeeder/cookies.txt")
        );
        assert_eq!(
            cfg.email_helper.as_deref(),
            Some("/home/tester/bin/email_pdf.py")
        );
        assert_eq!(
            cfg.email_python.as_deref(),
            Some("/home/tester/venvs/gws/bin/python")
        );
    }

    #[test]
    fn config_leaves_absolute_relative_and_missing_paths_alone() {
        let cfg = parse_config(
            r#"
            output_dir = "/srv/inbox"
            urls_path = "urls.txt"
            feeds_opml_path = "~other/feeds.opml"
            "#,
            Some(HOME),
        )
        .unwrap();
        assert_eq!(cfg.output_dir.as_deref(), Some("/srv/inbox"));
        assert_eq!(cfg.urls_path.as_deref(), Some("urls.txt"));
        // ~user is not supported; it passes through unchanged rather than guessing.
        assert_eq!(cfg.feeds_opml_path.as_deref(), Some("~other/feeds.opml"));
        assert_eq!(cfg.state_db_path, None);
    }

    #[test]
    fn tilde_expansion_handles_bare_tilde_and_no_home() {
        assert_eq!(expand_tilde_with_home("~", Some(HOME)).to_str(), Some(HOME));
        assert_eq!(expand_tilde_with_home("~/x", None).to_str(), Some("~/x"));
    }

    #[test]
    fn user_agent_names_the_project_and_a_real_contact_url() {
        // A placeholder contact domain is not cosmetic: publishers' WAFs read it as
        // a bad-faith crawler and return 403 (this cost us the Seattle Times feed).
        assert!(!USER_AGENT.contains("example.com"), "{USER_AGENT}");
        assert!(!USER_AGENT.contains("example.org"), "{USER_AGENT}");
        assert!(USER_AGENT.starts_with("rmfeeder/"));
        assert!(USER_AGENT.contains("(+https://"));
        // Version tracks Cargo.toml rather than a hand-typed literal.
        assert!(USER_AGENT.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn provenance_header_renders_origin_line_above_source_line() {
        let html = article_provenance_html(
            Some(("Feed", "Krebs on Security")),
            "https://example.com/post",
            "<p>Body</p>",
        );
        let feed_at = html
            .find("Feed: Krebs on Security")
            .expect("feed line present");
        let source_at = html.find("Source:").expect("source line present");
        assert!(feed_at < source_at, "origin line must precede source line");
        assert!(html.ends_with("<p>Body</p>"));
        assert_eq!(html.matches("Source:").count(), 1);
    }

    #[test]
    fn provenance_header_omits_origin_line_when_label_is_absent_or_blank() {
        for label in [None, Some(""), Some("   ")] {
            let html = article_provenance_html(
                label.map(|value| ("Feed", value)),
                "https://example.com/post",
                "<p>Body</p>",
            );
            assert!(!html.contains("Feed:"), "unexpected feed line for {label:?}");
            assert!(html.starts_with("<p class=\"article-source\">Source:"));
        }
    }

    #[test]
    fn provenance_header_escapes_the_label_and_the_url() {
        let html = article_provenance_html(
            Some(("Feed", "Tom & Jerry <Weekly>")),
            "https://example.com/?a=1&b=2",
            "<p>Body</p>",
        );
        assert!(html.contains("Feed: Tom &amp; Jerry &lt;Weekly&gt;"));
        assert!(!html.contains("<Weekly>"));
        assert!(html.contains("https://example.com/?a=1&amp;b=2"));
    }

    #[test]
    fn feed_and_channel_headers_differ_only_in_the_origin_word() {
        // The two provenance headers in a mixed bundle must stay visually
        // identical; pinning them here is what makes that structural rather than
        // a matter of remembering to edit both.
        let url = "https://example.com/post";
        let feed = article_provenance_html(Some(("Feed", "Some Name")), url, "<p>B</p>");
        let channel = article_provenance_html(Some(("Channel", "Some Name")), url, "<p>B</p>");
        assert_eq!(feed.replace("Feed: ", "Channel: "), channel);
    }

    #[test]
    fn title_with_origin_appends_label_and_drops_blank_ones() {
        assert_eq!(
            title_with_origin("An Article", Some("Krebs on Security")),
            "An Article (Krebs on Security)"
        );
        assert_eq!(
            title_with_origin("An Article", Some("  Padded  ")),
            "An Article (Padded)"
        );
        for label in [None, Some(""), Some("   ")] {
            assert_eq!(title_with_origin("An Article", label), "An Article");
        }
    }

    #[test]
    fn parses_existing_page_size_values_and_aliases() {
        assert_eq!(PageSize::parse("letter"), Some(PageSize::Letter));
        assert_eq!(PageSize::parse("rm1"), Some(PageSize::Rm1));
        assert_eq!(PageSize::parse("remarkable1"), Some(PageSize::Rm1));
        assert_eq!(PageSize::parse("rmpp"), Some(PageSize::Rpp));
        assert_eq!(PageSize::parse("rmpp-move"), Some(PageSize::RppMove));
        assert_eq!(PageSize::parse("rmppm"), Some(PageSize::RppMove));
        assert_eq!(PageSize::parse("rpp"), Some(PageSize::Rpp));
        assert_eq!(PageSize::parse("rpp-move"), Some(PageSize::RppMove));
        assert_eq!(PageSize::parse("remarkable-paper-pro"), Some(PageSize::Rpp));
        assert_eq!(
            PageSize::parse("remarkable-paper-pro-move"),
            Some(PageSize::RppMove)
        );
    }

    #[test]
    fn preserves_existing_css_size_values_and_page_css() {
        assert_eq!(PageSize::Letter.css_size_value(), "letter");
        assert_eq!(PageSize::Rm1.css_size_value(), "157.8mm 210.4mm");
        assert_eq!(PageSize::Rm2.css_size_value(), "157.8mm 210.4mm");
        assert_eq!(PageSize::Rpp.css_size_value(), "179.6mm 239.5mm");
        assert_eq!(PageSize::RppMove.css_size_value(), "179.6mm 239.5mm");
        assert_eq!(
            PageSize::Letter.page_override_css(),
            "@page { size: letter; }"
        );
        assert_eq!(
            PageSize::Rm1.page_override_css(),
            "@page { size: 157.8mm 210.4mm; }"
        );
        assert_eq!(
            PageSize::RppMove.page_override_css(),
            "@page { size: 179.6mm 239.5mm; }"
        );
    }

    #[test]
    fn parses_new_page_size_values_and_exposes_canonical_names() {
        assert_eq!(PageSize::parse("scribe"), Some(PageSize::Scribe));
        assert_eq!(
            PageSize::parse("supernote-a5x2"),
            Some(PageSize::SupernoteA5x2)
        );
        assert_eq!(
            PageSize::parse("boox-noteair4c-color"),
            Some(PageSize::BooxNoteAir4cColor)
        );
        assert_eq!(PageSize::parse("A6"), Some(PageSize::A6));
        assert_eq!(PageSize::parse("A5"), Some(PageSize::A5));
        assert_eq!(PageSize::parse("A4"), Some(PageSize::A4));
        assert_eq!(PageSize::parse("ipad13"), Some(PageSize::Ipad13));
        assert_eq!(PageSize::Scribe.as_str(), "scribe");
        assert_eq!(PageSize::A4.as_str(), "a4");
        assert_eq!(PageSize::Ipad11.as_str(), "ipad11");
    }

    #[test]
    fn exposes_target_metadata_for_new_page_sizes() {
        assert_eq!(PageSize::Scribe.width_px(), 1860);
        assert_eq!(PageSize::Scribe.height_px(), 2480);
        assert_eq!(PageSize::Scribe.dpi(), 300);
        assert_eq!(PageSize::Scribe.description(), "Kindle Scribe");

        assert_eq!(PageSize::A4.width_px(), 2480);
        assert_eq!(PageSize::A4.height_px(), 3508);
        assert_eq!(PageSize::A4.dpi(), 300);
        assert_eq!(PageSize::A4.description(), "ISO A4");
    }

    #[test]
    fn computes_css_sizes_for_new_page_sizes_from_pixels_and_dpi() {
        assert_eq!(PageSize::Scribe.css_size_value(), "157.480mm 209.973mm");
        assert_eq!(
            PageSize::SupernoteA5x.css_size_value(),
            "215.788mm 287.717mm"
        );
        assert_eq!(
            PageSize::BooxNoteAir4cColor.css_size_value(),
            "157.480mm 209.973mm"
        );
        assert_eq!(PageSize::A4.css_size_value(), "209.973mm 297.011mm");
        assert_eq!(PageSize::Ipad11.css_size_value(), "160.482mm 232.833mm");
    }

    #[test]
    fn exposes_stable_target_listing_output() {
        let listing = list_targets_csv();
        assert!(listing.starts_with("flag,width,height,description\n"));
        assert!(listing.contains("letter,2550,3300,US Letter\n"));
        assert!(listing.contains("rmpp-move,1620,2160,reMarkable Paper Pro Move\n"));
        assert!(listing.contains("boox-noteair4c-color,930,1240,Boox Note Air4 C Color Layer\n"));
        assert!(listing.contains("paperwhite,1264,1680,Kindle Paperwhite\n"));
        assert!(listing.contains("a4,2480,3508,ISO A4\n"));
        assert!(listing.contains("ipad13,2064,2752,iPad Pro 13-inch\n"));
        assert_eq!(PageSize::all_targets().len(), 22);
    }

    #[test]
    fn paperwhite_target_has_expected_metadata_and_layout_overrides() {
        assert_eq!(PageSize::parse("paperwhite"), Some(PageSize::Paperwhite));
        assert_eq!(
            PageSize::parse("kindle-paperwhite"),
            Some(PageSize::Paperwhite)
        );
        assert_eq!(PageSize::parse("kpw"), Some(PageSize::Paperwhite));
        assert_eq!(PageSize::parse("Paperwhite"), Some(PageSize::Paperwhite));
        assert_eq!(PageSize::Paperwhite.as_str(), "paperwhite");
        assert_eq!(PageSize::Paperwhite.width_px(), 1264);
        assert_eq!(PageSize::Paperwhite.height_px(), 1680);
        assert_eq!(PageSize::Paperwhite.dpi(), 300);
        assert_eq!(PageSize::Paperwhite.description(), "Kindle Paperwhite");
        assert_eq!(PageSize::Paperwhite.css_size_value(), "107.019mm 142.240mm");

        let css = PageSize::Paperwhite.page_override_css();
        assert!(css.contains("size: 107.019mm 142.240mm;"));
        assert!(css.contains("margin: 9mm;"));
        assert!(css.contains("font-size: 10pt;"));
        assert!((PageSize::Paperwhite.side_margins_pt() - 51.0236).abs() < 0.01);
    }
}

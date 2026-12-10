use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use chrono::Local;
use clap::{CommandFactory, Parser};
use reqwest::StatusCode;
use reqwest::blocking::Client;
use rmfeeder::categorize::{CategorizeInput, categorize};
use rmfeeder::multipdf;
use rmfeeder::{
    AppConfig, PageSize, USER_AGENT, YT_DELAY_DEFAULT_SECS, YtCookies,
    article_provenance_html, default_config_path, default_feeds_opml_path, expand_tilde_path,
    extractor, feeds, fetcher, instapaper, list_targets_csv, load_config_from_path, markdown,
    non_empty_trimmed, process_url_to_pdf_with_options, state, summarize_content_html,
    title_with_origin, youtube,
};

/// What a feed article's origin line is called, the counterpart to
/// `youtube::CHANNEL_LABEL`.
const FEED_LABEL: &str = "Feed";

const HELP_USAGE: &str = "\
rmfeeder [OPTIONS] <url1> [url2 ...]
       rmfeeder [OPTIONS] --file <path>
       rmfeeder [OPTIONS] --feeds [--feeds-file <feeds.opml>]
       rmfeeder [OPTIONS] --yt-watchlist
       rmfeeder [OPTIONS] --markdown <path>
       rmfeeder [OPTIONS] --markdown-dir <path>
       rmfeeder [OPTIONS] --stdin
       rmfeeder --clear-state
       rmfeeder --list-targets";

const HELP_AFTER: &str = "\
Examples:
  rmfeeder --feeds --limit 5
  rmfeeder --yt-watchlist --yt-limit 20 --page-size rmpp
  rmfeeder --markdown notes.md --summarize --pattern extract_wisdom
  cat notes.md | rmfeeder --stdin --output note.pdf

Defaults:
  --config defaults to ~/.config/rmfeeder/rmfeeder.toml
  --feeds uses ~/.config/rmfeeder/feeds.opml (or XDG_CONFIG_HOME)";

#[derive(Debug, Parser)]
#[command(
    name = "rmfeeder",
    about = "Build article/notes bundles as device-friendly PDFs",
    long_about = None,
    disable_help_subcommand = true,
    next_line_help = true,
    override_usage = HELP_USAGE,
    after_help = HELP_AFTER
)]
struct CliArgs {
    #[arg(
        long,
        value_name = "path",
        help_heading = "Maintenance",
        help = "Config file path (default: ~/.config/rmfeeder/rmfeeder.toml)"
    )]
    config: Option<String>,

    #[arg(
        long,
        value_name = "file.pdf",
        help_heading = "Output & Rendering",
        help = "Output PDF path (overrides timestamp naming)"
    )]
    output: Option<String>,

    #[arg(
        long,
        value_name = "path",
        help_heading = "Source Input (choose exactly one)",
        help = "Read URLs from a file (blank lines and # comments ignored)"
    )]
    file: Option<String>,

    #[arg(
        long,
        help_heading = "Source Input (choose exactly one)",
        help = "Use OPML feeds from default or configured path"
    )]
    feeds: bool,

    #[arg(
        long,
        help_heading = "Source Input (choose exactly one)",
        help = "Pull saved articles from the Instapaper home queue"
    )]
    instapaper: bool,

    #[arg(
        long,
        value_name = "feeds.opml",
        help_heading = "Source Input (choose exactly one)",
        help = "Use an explicit OPML file (implies --feeds)"
    )]
    feeds_file: Option<String>,

    #[arg(
        long,
        help_heading = "Source Input (choose exactly one)",
        help = "Pull from YouTube Watch Later"
    )]
    yt_watchlist: bool,

    #[arg(
        long,
        value_name = "path",
        help_heading = "Source Input (choose exactly one)",
        help = "Convert one markdown file to a single PDF entry"
    )]
    markdown: Option<String>,

    #[arg(
        long,
        value_name = "path",
        help_heading = "Source Input (choose exactly one)",
        help = "Convert a directory of markdown files into one bundle"
    )]
    markdown_dir: Option<String>,

    #[arg(
        long,
        help_heading = "Source Input (choose exactly one)",
        help = "Read markdown content from stdin"
    )]
    stdin: bool,

    #[arg(
        value_name = "url",
        help_heading = "Source Input (choose exactly one)",
        help = "One or more direct URLs"
    )]
    urls: Vec<String>,

    #[arg(
        long,
        value_name = "seconds",
        help_heading = "Output & Rendering",
        help = "Delay between fetches"
    )]
    delay: Option<u64>,

    #[arg(
        long,
        value_name = "name",
        help_heading = "Output & Rendering",
        help = "Target device/page profile (run --list-targets)"
    )]
    page_size: Option<String>,

    #[arg(
        long,
        help_heading = "Summarization",
        help = "Use fabric to summarize content before rendering"
    )]
    summarize: bool,

    #[arg(
        long,
        value_name = "name",
        help_heading = "Summarization",
        help = "fabric pattern to use (implies --summarize)"
    )]
    pattern: Option<String>,

    #[arg(
        long,
        value_name = "N",
        help_heading = "YouTube Options",
        help = "Limit only YouTube items"
    )]
    yt_limit: Option<usize>,

    #[arg(
        long,
        value_name = "name",
        help_heading = "YouTube Options",
        help = "YouTube summary pattern (default: youtube_summary)"
    )]
    yt_pattern: Option<String>,

    #[arg(
        long,
        value_name = "name",
        help_heading = "YouTube Options",
        help = "Browser/profile for auth cookies (default: chrome)"
    )]
    cookies_from_browser: Option<String>,

    #[arg(
        long,
        value_name = "path",
        help_heading = "YouTube Options",
        help = "Netscape cookie file for yt-dlp --cookies (preferred over --cookies-from-browser)"
    )]
    yt_cookies_file: Option<String>,

    #[arg(
        long,
        help_heading = "YouTube Options",
        help = "Do not mark processed videos as watched"
    )]
    no_mark_watched: bool,

    #[arg(
        long,
        help_heading = "Output & Rendering",
        help = "Skip LLM categorization; produce a flat bundle (applies to all multi-item modes)"
    )]
    no_categories: bool,

    #[arg(
        long,
        value_name = "N",
        help_heading = "Source Input (choose exactly one)",
        help = "Limit items pulled from Instapaper (applies to --instapaper only)"
    )]
    instapaper_limit: Option<usize>,

    #[arg(
        long,
        value_name = "ms",
        default_value_t = 750,
        help_heading = "Source Input (choose exactly one)",
        help = "Milliseconds to wait between successive Instapaper /parse calls"
    )]
    instapaper_stagger_ms: u64,

    #[arg(
        long,
        help_heading = "Source Input (choose exactly one)",
        help = "Do not move read bookmarks to the Instapaper archive (test runs leave it untouched)"
    )]
    no_archive: bool,

    #[arg(
        long,
        value_name = "N",
        help_heading = "Output & Rendering",
        help = "Shared item limit (feeds, yt, markdown-dir)"
    )]
    limit: Option<usize>,

    #[arg(
        long,
        help_heading = "Maintenance",
        help = "Clear seen-item state DB and exit (when no source is selected)"
    )]
    clear_state: bool,

    #[arg(
        long,
        help_heading = "Maintenance",
        help = "Clear only feed article state and exit (when no source is selected)"
    )]
    clear_feeds_state: bool,

    #[arg(
        long,
        help_heading = "Maintenance",
        help = "Clear only YouTube watchlist state and exit (when no source is selected)"
    )]
    clear_yt_state: bool,

    #[arg(
        long,
        help_heading = "Maintenance",
        help = "Print page-size target table as CSV and exit"
    )]
    list_targets: bool,

    #[arg(
        long,
        help_heading = "Output & Rendering",
        help = "Do NOT auto-email the finished bundle PDF (overrides config email_to)"
    )]
    no_email: bool,
}

struct UrlCandidate {
    url: String,
    source: SourceKind,
    use_seen_state: bool,
    toc_section: Option<String>,
    /// Name of the originating feed, for feed candidates only. `None` for URLs
    /// supplied directly by argument or file -- those have no feed to name.
    feed_label: Option<String>,
}

struct PendingArticle {
    /// Title as rendered, origin label included.
    title: String,
    source_hint: String,
    /// Title as offered to the categoriser. Held separately from `title` because
    /// an origin label is provenance, not subject matter: feeding publisher names
    /// into a thematic grouper biases it toward publisher-shaped sections, which
    /// is the opposite of what categorisation is for.
    title_for_cat: String,
    summary_for_cat: String,
    content_html: String,
    fallback_section: Option<String>,
}

/// What to call the feed an article came from.
///
/// The OPML outline title wins because it is what the user curated in their
/// reader, so the bundle matches what they expect to see; the feed document's own
/// title covers outlines that omit a label; the feed URL's domain is the last
/// resort.
///
/// That last tier deliberately reads the *feed* URL, not the article's. An
/// aggregator feed (Hacker News, Google News) links out to many different sites,
/// so falling back to each article's own domain would print `Feed: nytimes.com`
/// and `Feed: bbc.co.uk` for items of one feed -- naming the destination while
/// claiming to name the feed. Using the feed URL keeps the label honest, and
/// makes it constant for every article of a given feed.
fn resolve_feed_label(
    opml_title: Option<&str>,
    feed_doc_title: Option<&str>,
    feed_url: &str,
) -> Option<String> {
    non_empty_trimmed(opml_title)
        .or_else(|| non_empty_trimmed(feed_doc_title))
        .map(ToString::to_string)
        .or_else(|| domain_from_url(feed_url))
}

fn domain_from_url(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
}

#[derive(Clone, Copy)]
struct SourceSelection {
    label: &'static str,
    kind: SourceKind,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SourceKind {
    UrlArgs,
    UrlFile,
    Feeds,
    Instapaper,
    YtWatchlist,
    MarkdownFile,
    MarkdownDir,
    Stdin,
}

impl SourceKind {
    /// Short name used in progress logs and as the last-resort `source_hint`
    /// when a URL yields no domain.
    fn as_str(self) -> &'static str {
        match self {
            SourceKind::UrlArgs => "arg",
            SourceKind::UrlFile => "file",
            SourceKind::Feeds => "feeds",
            SourceKind::Instapaper => "instapaper",
            SourceKind::YtWatchlist => "yt-watchlist",
            SourceKind::MarkdownFile => "markdown",
            SourceKind::MarkdownDir => "markdown-dir",
            SourceKind::Stdin => "stdin",
        }
    }
}

fn main() {
    let cli = CliArgs::parse();
    if cli.list_targets {
        print!("{}", list_targets_csv());
        return;
    }

    let config_path = cli
        .config
        .clone()
        .unwrap_or_else(|| default_config_path().to_string_lossy().to_string());

    let config = match load_config_from_path(&config_path) {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("Error: failed to load config {}: {}", config_path, e);
            std::process::exit(1);
        }
    };

    let input_file: Option<String> = cli.file.clone();
    let output_path: Option<String> = cli.output.as_deref().map(|p| {
        expand_tilde_path(p).to_string_lossy().into_owned()
    });
    let mut output_dir: Option<String> = config.as_ref().and_then(|c| c.output_dir.clone());
    let mut delay_secs: u64 = config.as_ref().and_then(|c| c.delay).unwrap_or(0);
    let mut summarize = config.as_ref().and_then(|c| c.summarize).unwrap_or(false);
    let mut pattern: String = config
        .as_ref()
        .and_then(|c| c.pattern.clone())
        .unwrap_or_else(|| "summarize".to_string());
    let mut page_size = config
        .as_ref()
        .and_then(|c| c.page_size.as_deref())
        .map(parse_page_size)
        .unwrap_or(PageSize::Letter);

    let mut feeds_enabled = cli.feeds;
    let yt_watchlist_enabled = cli.yt_watchlist;
    let instapaper_enabled = cli.instapaper;
    let clear_state = cli.clear_state;
    let clear_feeds_state = cli.clear_feeds_state;
    let clear_yt_state = cli.clear_yt_state;

    let mut feeds_limit: usize = config.as_ref().and_then(|c| c.limit).unwrap_or(3);
    let mut markdown_limit: Option<usize> = config.as_ref().and_then(|c| c.limit);
    let mut opml_path: Option<String> = config.as_ref().and_then(|c| c.feeds_opml_path.clone());

    let mut yt_limit: usize = config.as_ref().and_then(|c| c.yt_limit).unwrap_or(10);
    let mut yt_pattern: String = config
        .as_ref()
        .and_then(|c| c.yt_pattern.clone())
        .unwrap_or_else(|| "youtube_summary".to_string());
    // Slow the per-video loop down between videos as well: each individual
    // fetch self-throttles via YT_DLP_THROTTLE_ARGS, but what tripped YouTube
    // was the cadence *between* consecutive videos (fetch → mark-watched →
    // next fetch with no gap). Explicit config/CLI values still override.
    let yt_delay: u64 =
        config.as_ref().and_then(|c| c.yt_delay).unwrap_or(YT_DELAY_DEFAULT_SECS);
    let mut yt_cookies_browser: String = config
        .as_ref()
        .and_then(|c| c.yt_cookies_browser.clone())
        .unwrap_or_else(|| "chrome".to_string());
    let mut yt_cookies_file: Option<String> = config
        .as_ref()
        .and_then(|c| c.yt_cookies_file.clone())
        .filter(|v| !v.trim().is_empty())
        .map(|v| v.trim().to_string());
    let mut yt_mark_watched_on_success: bool = config
        .as_ref()
        .and_then(|c| c.yt_mark_watched_on_success)
        .unwrap_or(true);

    // Instapaper home-queue pull; token comes from the environment
    let mut instapaper_limit: usize = config.as_ref().and_then(|c| c.instapaper_limit).unwrap_or(6);
    let mut instapaper_archive_on_success: bool = config
        .as_ref()
        .and_then(|c| c.instapaper_archive_on_success)
        .unwrap_or(true);

    let mut state_db_path: Option<String> = config.as_ref().and_then(|c| c.state_db_path.clone());

    let direct_urls: Vec<String> = cli.urls.clone();
    let markdown_file: Option<String> = cli.markdown.clone();
    let markdown_dir: Option<String> = cli.markdown_dir.clone();
    let stdin_enabled = cli.stdin;
    let mut feeds_file_flag_used = false;
    if let Some(value) = cli.delay {
        delay_secs = value;
    }
    if let Some(value) = cli.page_size {
        page_size = parse_page_size(&value);
    }
    if cli.summarize {
        summarize = true;
    }
    if let Some(value) = cli.pattern {
        pattern = value;
        summarize = true;
    }
    if let Some(value) = cli.limit {
        feeds_limit = value;
        yt_limit = value;
        markdown_limit = Some(value);
    }
    if let Some(value) = cli.yt_limit {
        yt_limit = value;
    }
    if let Some(value) = cli.yt_pattern {
        yt_pattern = value;
    }
    if let Some(value) = cli.cookies_from_browser {
        yt_cookies_browser = value;
    }
    if let Some(value) = cli.yt_cookies_file {
        if value.trim().is_empty() {
            eprintln!("Warning: --yt-cookies-file is empty; falling back to browser cookies");
        } else {
            yt_cookies_file = Some(value.trim().to_string());
        }
    }
    if cli.no_mark_watched {
        yt_mark_watched_on_success = false;
    }
    if let Some(value) = cli.instapaper_limit {
        instapaper_limit = value.max(1);
    }
    if cli.no_archive {
        instapaper_archive_on_success = false;
    }

    let yt_cookies = match yt_cookies_file {
        Some(path) => YtCookies::File(expand_tilde_path(&path)),
        None => YtCookies::Browser(yt_cookies_browser),
    };
    if let Some(value) = cli.feeds_file {
        opml_path = Some(value);
        feeds_enabled = true;
        feeds_file_flag_used = true;
    }

    let explicit_input_requested = !direct_urls.is_empty()
        || input_file.is_some()
        || feeds_enabled
        || instapaper_enabled
        || yt_watchlist_enabled
        || markdown_file.is_some()
        || markdown_dir.is_some()
        || stdin_enabled;

    let clear_mode_for_exit = if clear_state {
        Some((state::ClearMode::All, "Cleared state DB"))
    } else if clear_feeds_state {
        Some((state::ClearMode::Feeds, "Cleared feeds state"))
    } else if clear_yt_state {
        Some((state::ClearMode::Yt, "Cleared YouTube state"))
    } else {
        None
    };

    if let Some((mode, msg)) = clear_mode_for_exit {
        if !explicit_input_requested {
            match state::init_state_db(mode, state_db_path.take()) {
                Ok(_) => {
                    println!("{}", msg);
                    return;
                }
                Err(e) => {
                    eprintln!("Error: failed to clear state DB: {}", e);
                    std::process::exit(1);
                }
            }
        }
    }

    let mut selected_sources: Vec<SourceSelection> = Vec::new();
    if !direct_urls.is_empty() {
        selected_sources.push(SourceSelection {
            label: "URL args",
            kind: SourceKind::UrlArgs,
        });
    }
    if input_file.is_some() {
        selected_sources.push(SourceSelection {
            label: "--file",
            kind: SourceKind::UrlFile,
        });
    }
    if feeds_enabled {
        selected_sources.push(SourceSelection {
            label: if feeds_file_flag_used {
                "--feeds-file"
            } else {
                "--feeds"
            },
            kind: SourceKind::Feeds,
        });
    }
    if instapaper_enabled {
        selected_sources.push(SourceSelection {
            label: "--instapaper",
            kind: SourceKind::Instapaper,
        });
    }
    if yt_watchlist_enabled {
        selected_sources.push(SourceSelection {
            label: "--yt-watchlist",
            kind: SourceKind::YtWatchlist,
        });
    }
    if markdown_file.is_some() {
        selected_sources.push(SourceSelection {
            label: "--markdown",
            kind: SourceKind::MarkdownFile,
        });
    }
    if markdown_dir.is_some() {
        selected_sources.push(SourceSelection {
            label: "--markdown-dir",
            kind: SourceKind::MarkdownDir,
        });
    }
    if stdin_enabled {
        selected_sources.push(SourceSelection {
            label: "--stdin",
            kind: SourceKind::Stdin,
        });
    }

    if selected_sources.len() > 1 {
        let first = selected_sources[0].label;
        let second = selected_sources[1].label;
        eprintln!(
            "error: conflicting source flags: {} and {} cannot be used together",
            first, second
        );
        std::process::exit(1);
    }

    let selected_source_kind = selected_sources.first().map(|s| s.kind);

    if let Some(path) = markdown_file {
        let output_path =
            output_path.unwrap_or_else(|| render_output_path("Note", summarize, output_dir.take()));
        run_markdown_file_mode(
            &path,
            &output_path,
            summarize,
            &pattern,
            page_size,
            config.as_ref(),
            cli.no_email,
        );
        return;
    }

    if let Some(path) = markdown_dir {
        let output_path = output_path
            .unwrap_or_else(|| render_output_path("Notes", summarize, output_dir.take()));
        let no_categories = cli.no_categories
            || config.as_ref().and_then(|c| c.categorize).map(|v| !v).unwrap_or(false);
        run_markdown_dir_mode(
            &path,
            &output_path,
            summarize,
            &pattern,
            markdown_limit,
            page_size,
            no_categories,
            config.as_ref(),
            cli.no_email,
        );
        return;
    }

    if stdin_enabled {
        let output_path =
            output_path.unwrap_or_else(|| render_output_path("Note", summarize, output_dir.take()));
        run_stdin_mode(
            &output_path,
            summarize,
            &pattern,
            page_size,
            config.as_ref(),
            cli.no_email,
        );
        return;
    }

    let mut url_candidates: Vec<UrlCandidate> = direct_urls
        .iter()
        .map(|url| UrlCandidate {
            url: url.clone(),
            source: SourceKind::UrlArgs,
            use_seen_state: false,
            toc_section: None,
            feed_label: None,
        })
        .collect();

    if let Some(path) = input_file {
        let file = File::open(&path).unwrap_or_else(|e| {
            eprintln!("Error: failed to open {}: {}", path, e);
            std::process::exit(1);
        });
        let reader = BufReader::new(file);
        for line in reader.lines() {
            let line = line.unwrap_or_else(|e| {
                eprintln!("Error: failed to read {}: {}", path, e);
                std::process::exit(1);
            });
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            url_candidates.push(UrlCandidate {
                url: trimmed.to_string(),
                source: SourceKind::UrlFile,
                use_seen_state: false,
                toc_section: None,
                feed_label: None,
            });
        }
    }

    let using_source_workflows = feeds_enabled || instapaper_enabled || yt_watchlist_enabled;

    if url_candidates.is_empty() && !using_source_workflows {
        print_usage_and_exit(1);
    }

    if selected_source_kind == Some(SourceKind::UrlArgs) && direct_urls.len() == 1 {
        let output_path = output_path
            .unwrap_or_else(|| render_output_path("Article", summarize, output_dir.take()));

        eprintln!(
            "Mode: {}",
            if summarize {
                "single-summary"
            } else {
                "single"
            }
        );
        if summarize {
            eprintln!("Pattern: {}", pattern);
        }
        eprintln!("Page size: {}", page_size.as_str());

        let url = &direct_urls[0];
        match process_url_to_pdf_with_options(url, &output_path, summarize, &pattern, page_size) {
            Ok(_) => {
                println!("Wrote {}", output_path);
                maybe_auto_email_pdf(&output_path, config.as_ref(), cli.no_email);
            }
            Err(e) => {
                eprintln!("Error: {}", e);
                std::process::exit(1);
            }
        }
        return;
    }

    if summarize && yt_watchlist_enabled {
        eprintln!(
            "Note: --summarize does not apply to yt-watchlist items (already summary-driven)."
        );
    }

    let output_path = output_path.unwrap_or_else(|| {
        // Label by source type; YT is inherently summarized so it never gets a
        // redundant " Summary" tag.
        let (base_label, summary_suffix) = if yt_watchlist_enabled {
            ("YT Watchlist", false)
        } else if instapaper_enabled {
            ("Instapaper", summarize)
        } else if feeds_enabled {
            ("Feeds", summarize)
        } else {
            ("URLs", summarize)
        };
        render_output_path(base_label, summary_suffix, output_dir.take())
    });

    let no_categories = cli.no_categories
        || config.as_ref().and_then(|c| c.categorize).map(|v| !v).unwrap_or(false);

    let mut pending: Vec<PendingArticle> = Vec::new();
    let mut attempted = 0usize;
    let mut included = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;

    let clear_mode = if clear_state {
        state::ClearMode::All
    } else if clear_feeds_state {
        state::ClearMode::Feeds
    } else if clear_yt_state {
        state::ClearMode::Yt
    } else {
        state::ClearMode::None
    };

    let mut state = if !matches!(clear_mode, state::ClearMode::None) || feeds_enabled || yt_watchlist_enabled {
        match state::init_state_db(clear_mode, state_db_path.take()) {
            Ok(db) => Some(db),
            Err(e) => {
                eprintln!("Error: failed to initialize state DB: {}", e);
                std::process::exit(1);
            }
        }
    } else {
        None
    };

    let mut seen_urls_in_run = HashSet::new();

    if feeds_enabled {
        let opml_path =
            opml_path.unwrap_or_else(|| default_feeds_opml_path().to_string_lossy().to_string());

        let feed_sources = match feeds::load_opml_feed_sources(&opml_path) {
            Ok(urls) => urls,
            Err(e) => {
                eprintln!("Error: failed to parse OPML {}: {}", opml_path, e);
                std::process::exit(1);
            }
        };

        if feed_sources.is_empty() {
            eprintln!("Warning: no feed URLs found in {}", opml_path);
        } else {
            let client = Client::builder()
                .user_agent(USER_AGENT)
                .build()
                .unwrap_or_else(|e| {
                    eprintln!("Error: failed to build HTTP client: {}", e);
                    std::process::exit(1);
                });

            for feed_source in feed_sources {
                match feeds::fetch_feed_links(&client, &feed_source.feed_url, feeds_limit) {
                    Ok(fetched) => {
                        let feed_label = resolve_feed_label(
                            feed_source.title.as_deref(),
                            fetched.title.as_deref(),
                            &feed_source.feed_url,
                        );
                        for link in fetched.links {
                            url_candidates.push(UrlCandidate {
                                url: link,
                                source: SourceKind::Feeds,
                                use_seen_state: true,
                                toc_section: feed_source.section.clone(),
                                feed_label: feed_label.clone(),
                            });
                        }
                    }
                    Err(e) => {
                        eprintln!("Warning: {}: {}", feed_source.feed_url, e);
                    }
                }
            }
        }
    }

    let mut instapaper_ids_for_archive: Vec<u64> = Vec::new();
    let mut seen_keys_for_commit: Vec<String> = Vec::new();
    let mut ip_client: Option<instapaper::Instapaper> = None;
    if instapaper_enabled {
        // Read the token once up front; fail fast (no retry, no partial work)
        // before we touch any API calls.
        let token = std::env::var(instapaper::TOKEN_ENV_VAR).unwrap_or_default();
        if token.trim().is_empty() {
            eprintln!(
                "Error: --instapaper requires the {} environment variable",
                instapaper::TOKEN_ENV_VAR
            );
            std::process::exit(1);
        }
        let base_override = std::env::var(instapaper::BASE_URL_ENV_VAR).ok();
        let client_res = match base_override.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(base) => instapaper::Instapaper::with_base(base, token),
            None => instapaper::Instapaper::new(token),
        };
        let client = match client_res {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Error: failed to construct Instapaper client: {}", e);
                std::process::exit(1);
            }
        };
        let bookmarks = match client.list_home(instapaper_limit) {
            Ok(bms) => bms,
            Err(e) => {
                eprintln!("Error: failed to list Instapaper home queue: {}", e);
                std::process::exit(1);
            }
        };
        if bookmarks.is_empty() {
            eprintln!("Instapaper home queue is empty (instapaper_limit={})", instapaper_limit);
        } else {
            let mut ip_included = 0usize;
            let mut ip_processed = 0usize; // success + failure — drives the stagger sleep
            for bm in &bookmarks {
                if ip_included >= instapaper_limit {
                    break;
                }
                // Stagger between /parse calls. The API is per-account rate-limited
                // and `parse` on JS-heavy pages is slow — leave a little breathing
                // room, even after a *failed* item, so failures can't burst straight
                // through the limit with no pause applied between them.
                if ip_processed > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(cli.instapaper_stagger_ms));
                }
                attempted += 1;

                let Some(url) = bm.url.as_deref().filter(|u| !u.trim().is_empty()) else {
                    eprintln!("Skipping instapaper:{} (no URL)", bm.id);
                    ip_processed += 1;
                    continue;
                };

                // Fetch the parsed article. The v2 API returns JSON: metadata
                // (title/author/description) plus content.body — cleaned HTML of
                // the page, exactly what we want in the final PDF body. See
                // references/instapaper-API.md for the shape we parse into.
                eprintln!("Parsing instapaper:{} → {}", bm.id, url);
                let parsed = match client.parse_bookmark(bm.id) {
                    Ok(h) => h,
                    Err(e) => {
                        failed += 1;
                        eprintln!("Skipping instapaper:{} parse: {}", bm.id, e);
                        ip_processed += 1;
                        continue;
                    }
                };

                // `content.body` is the article HTML to embed in the bundle.
                let article_html = parsed.content.body.unwrap_or_default();
                if article_html.trim().is_empty() {
                    failed += 1;
                    eprintln!("Skipping instapaper:{} (empty content.body)", bm.id);
                    ip_processed += 1;
                    continue;
                }

                // Title: prefer the bookmark's own title (the user may have
                // renamed a saved item), fall back to the page metadata the
                // parser extracted, and only then to the bare URL.
                let preferred_title = bm
                    .title
                    .clone()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let meta_title = parsed
                    .metadata
                    .as_ref()
                    .and_then(|m| m.title.clone())
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let title_raw = if !preferred_title.is_empty() {
                    preferred_title
                } else if !meta_title.is_empty() {
                    meta_title
                } else {
                    url.to_string()
                };

                // Author provenance: the bookmark list response often carries an
                // `author` string (for some sites) but frequently `null`. The
                // `/parse` metadata is more likely to resolve one — that's the
                // whole point of calling this endpoint, alongside fetching body.
                let author_for_provenance: Option<String> = if !bm.author.as_deref().unwrap_or("").is_empty() {
                    bm.author.clone()
                } else {
                    parsed
                        .metadata
                        .as_ref()
                        .and_then(|m| m.author.as_ref())
                        .and_then(|a| a.name.clone())
                };

                // When --summarize applies, ask fabric to summarise the body.
                // Pass only a short opening for categoriser context, not the full HTML.
                let (body_html, summary_text) = if summarize {
                    match summarize_content_html(&article_html, &pattern) {
                        Ok(s_html) => {
                            let md = s_html.clone();
                            (s_html, md)
                        }
                        Err(e) => {
                            failed += 1;
                            eprintln!("Skipping instapaper:{} summary: {}", bm.id, e);
                            ip_processed += 1;
                            continue;
                        }
                    }
                } else {
                    // No summarise: the body is already a full article; give the
                    // categoriser just its opening, not the whole page.
                    (article_html.clone(), instapaper::excerpt_opening(&article_html))
                };

                let provenance = article_provenance_html(
                    Some((
                        "Instapaper",
                        author_for_provenance
                            .as_deref()
                            .unwrap_or(title_raw.as_str()),
                    )),
                    url,
                    &body_html,
                );

                pending.push(PendingArticle {
                    title_for_cat: title_raw.clone(),
                    summary_for_cat: summary_text,
                    source_hint: "instapaper".to_string(),
                    title: title_with_origin(&title_raw, author_for_provenance.as_deref()),
                    content_html: provenance,
                    fallback_section: Some("Instapaper".to_string()),
                });
                included += 1;
                ip_included += 1;
                ip_processed += 1;
                instapaper_ids_for_archive.push(bm.id);
            }
            eprintln!("Instapaper: {} of {} items included (limit={})", ip_included, bookmarks.len(), instapaper_limit);
        }
        ip_client = Some(client);
    }

    for candidate in url_candidates {
        if !seen_urls_in_run.insert(candidate.url.clone()) {
            continue;
        }

        attempted += 1;

        if candidate.use_seen_state
            && let Some(db) = state.as_mut()
        {
            match db.should_emit(&candidate.url) {
                Ok(false) => {
                    skipped += 1;
                    eprintln!(
                        "already seen, skipping item: {} [source={}]",
                        candidate.url, candidate.source.as_str()
                    );
                    continue;
                }
                Ok(true) => {}
                Err(e) => {
                    eprintln!("Warning: state check failed for {}: {}", candidate.url, e);
                }
            }
        }

        eprintln!("Fetching {}", candidate.url);
        let normalized = match fetcher::normalize_url(&candidate.url) {
            Ok(value) => value,
            Err(e) => {
                failed += 1;
                eprintln!("Skipping {}: invalid URL: {}", candidate.url, e);
                continue;
            }
        };

        let html = match fetcher::fetch_html(&normalized) {
            Ok(body) => body,
            Err(e) => {
                failed += 1;
                if let Some(status) = e.status() {
                    if status == StatusCode::FORBIDDEN {
                        eprintln!("Skipping {}: got 403 Forbidden", candidate.url);
                    } else {
                        eprintln!("Skipping {}: HTTP {}", candidate.url, status);
                    }
                } else {
                    eprintln!("Skipping {}: request error: {}", candidate.url, e);
                }
                continue;
            }
        };

        let article = match extractor::extract_article(&html, Some(&normalized)) {
            Some(value) => value,
            None => {
                failed += 1;
                eprintln!("Skipping {}: extraction failed", candidate.url);
                continue;
            }
        };

        let body_html = if summarize {
            match summarize_content_html(article.content.as_ref(), &pattern) {
                Ok(value) => value,
                Err(e) => {
                    failed += 1;
                    eprintln!("Skipping {}: summary failed: {}", candidate.url, e);
                    continue;
                }
            }
        } else {
            article.content.to_string()
        };

        // Feed items always carry the provenance header, summarised or not, the way
        // --yt-watchlist does for its videos. Argument and file URLs keep their
        // existing behaviour: a source line only when summarising, and never a feed
        // line, since `feed_label` is `None` for everything but feeds.
        let content_html = if candidate.source == SourceKind::Feeds || summarize {
            article_provenance_html(
                candidate.feed_label.as_deref().map(|label| (FEED_LABEL, label)),
                &normalized,
                &body_html,
            )
        } else {
            body_html
        };

        // Passed raw: `build_bundle_html` escapes titles at both the TOC and the
        // heading, and escaping here too would double-encode entities.
        let title = title_with_origin(&article.title, candidate.feed_label.as_deref());

        let source_hint = domain_from_url(&candidate.url)
            .unwrap_or_else(|| candidate.source.as_str().to_string());
        pending.push(PendingArticle {
            title_for_cat: article.title.clone(),
            summary_for_cat: article.title,
            source_hint,
            title,
            content_html,
            fallback_section: candidate.toc_section.clone(),
        });
        included += 1;

        if candidate.use_seen_state {
            seen_keys_for_commit.push(candidate.url.clone());
        }

        if delay_secs > 0 {
            thread::sleep(Duration::from_secs(delay_secs));
        }
    }

    if yt_watchlist_enabled {
        eprintln!("Fetching Watch Later list...");
        let videos = match youtube::fetch_watch_later(&yt_cookies) {
            Ok(videos) => videos,
            Err(e) => {
                eprintln!("Error: failed to fetch watch list: {}", e);
                std::process::exit(1);
            }
        };

        let mut yt_included = 0usize;
        for video in videos {
            if yt_included >= yt_limit {
                break;
            }

            attempted += 1;
            let state_key = format!("yt::{}", video.url);

            if let Some(db) = state.as_mut() {
                match db.should_emit(&state_key) {
                    Ok(false) => {
                        skipped += 1;
                        eprintln!(
                            "already seen, skipping item: {} [source=yt-watchlist]",
                            video.url
                        );
                        continue;
                    }
                    Ok(true) => {}
                    Err(e) => {
                        eprintln!("Warning: state check failed for {}: {}", video.url, e);
                    }
                }
            }

            eprintln!("Processing {}", video.url);
            let started = std::time::Instant::now();
            let summary_text = match youtube::fetch_video_summary_text(&video.url, &yt_pattern) {
                Ok(value) => value,
                Err(e) => {
                    failed += 1;
                    eprintln!(
                        "Skipping {}: summary failed after {}s: {}",
                        video.url,
                        started.elapsed().as_secs(),
                        e
                    );
                    continue;
                }
            };
            eprintln!(
                "OK {} ({}s, {} words)",
                video.url,
                started.elapsed().as_secs(),
                summary_text.split_whitespace().count()
            );

            let body_html = youtube::summary_text_to_html(
                &summary_text,
                &video.url,
                video.channel_name.as_deref(),
            );

            let article_title = title_with_origin(&video.title, video.channel_name.as_deref());

            pending.push(PendingArticle {
                source_hint: video.channel_name.clone().unwrap_or_else(|| "YouTube".to_string()),
                title_for_cat: article_title.clone(),
                summary_for_cat: summary_text,
                title: article_title,
                content_html: body_html,
                fallback_section: Some("YouTube Watchlist".to_string()),
            });
            included += 1;
            yt_included += 1;

            seen_keys_for_commit.push(state_key);

            if yt_mark_watched_on_success
                && let Err(e) = youtube::mark_watched(&yt_cookies, &video.url)
            {
                eprintln!("Warning: failed to mark watched {}: {}", video.url, e);
            }

            if yt_delay > 0 {
                thread::sleep(Duration::from_secs(yt_delay));
            }
        }
    }

    let articles = build_articles(pending, no_categories);

    if articles.is_empty() {
        eprintln!("Error: no items were included in output");
        eprintln!(
            "Summary: attempted={} included={} skipped={} failed={}",
            attempted, included, skipped, failed
        );
        std::process::exit(1);
    }

    eprintln!("Mode: unified-bundle");
    if summarize {
        eprintln!("Pattern: {}", pattern);
    }
    if yt_watchlist_enabled {
        eprintln!("YouTube pattern: {}", yt_pattern);
    }
    eprintln!("Page size: {}", page_size.as_str());

    // Cover copy reflects what the bundle actually contains (see also the output-path
    // label logic above -- same source-kind priority). Mixed runs get a combined title
    // rather than mislabeling one source.
    let (cover_title, cover_subtitle) = if yt_watchlist_enabled && instapaper_enabled {
        ("Feeds & YouTube", "Fresh articles and videos from your subscriptions")
    } else if yt_watchlist_enabled {
        ("YouTube Watchlist", "Videos queued up for you")
    } else if instapaper_enabled {
        ("Instapaper", "Saved for later — now ready")
    } else if feeds_enabled {
        ("This Week's Feeds", "Fresh from your subscriptions")
    } else {
        ("Collected Articles", "Saved & queued reading")
    };

    match multipdf::generate_pdf_bundle_with_sections(
        &articles,
        &output_path,
        cover_title,
        cover_subtitle,
        page_size,
    ) {
        Ok(_) => {
            if let Some(db) = state.as_mut() {
                for key in &seen_keys_for_commit {
                    if let Err(e) = db.mark_seen(key) {
                        eprintln!("Warning: failed to update state for {}: {}", key, e);
                    }
                }
            }
            eprintln!(
                "Summary: attempted={} included={} skipped={} failed={}",
                attempted, included, skipped, failed
            );
            println!("Wrote {}", output_path);
            maybe_auto_email_pdf(&output_path, config.as_ref(), cli.no_email);

            // Archive successfully-published Instapaper bookmarks. Per §2 of the
            // handoff: `mark_read` runs ONLY on PDF build success — this is the
            // point at which we know the article actually made it into a bundle
            // (rather than silently dropping a parse/summary failure mid-loop).
            // With --no-archive (or instapaper_archive_on_success = false) we
            // deliberately skip the move, leaving Instapaper untouched.
            if !instapaper_ids_for_archive.is_empty() {
                if let Some(client) = ip_client.as_ref() {
                    if instapaper_archive_on_success {
                        archive_instapaper_success(client, &instapaper_ids_for_archive);
                    } else {
                        eprintln!(
                            "Instapaper: archiving skipped (--no-archive); {} bookmarks left in home",
                            instapaper_ids_for_archive.len()
                        );
                    }
                }
            }
        }
        Err(e) => {
            eprintln!("Error: failed to generate PDF: {}", e);
            std::process::exit(1);
        }
    }
}

fn run_markdown_file_mode(
    path: &str,
    output_path: &str,
    summarize: bool,
    pattern: &str,
    page_size: PageSize,
    config: Option<&AppConfig>,
    cli_no_email: bool,
) {
    let path_buf = PathBuf::from(path);
    if !path_buf.is_file() {
        eprintln!("error: file not found: {}", path);
        std::process::exit(1);
    }

    let article =
        markdown_file_to_bundle_article(&path_buf, summarize, pattern).unwrap_or_else(|e| {
            eprintln!("error: failed to read {}: {}", path, e);
            std::process::exit(1);
        });

    let cover_subtitle = format!("Source: {} • Entries: 1", path_buf.to_string_lossy());
    let articles = vec![article];
    match multipdf::generate_pdf_bundle_with_render_options(
        &articles,
        output_path,
        &articles[0].title,
        &cover_subtitle,
        page_size,
        false,
        false,
    ) {
        Ok(_) => {
            println!("Wrote {}", output_path);
            maybe_auto_email_pdf(output_path, config, cli_no_email);
        }
        Err(e) => {
            eprintln!("Error: failed to generate PDF: {}", e);
            std::process::exit(1);
        }
    }
}

fn build_articles(pending: Vec<PendingArticle>, no_categories: bool) -> Vec<multipdf::BundleArticle> {
    if no_categories || pending.len() <= 1 {
        return pending
            .into_iter()
            .map(|p| multipdf::BundleArticle {
                section: p.fallback_section,
                title: p.title,
                content_html: p.content_html,
            })
            .collect();
    }

    let inputs: Vec<CategorizeInput> = pending
        .iter()
        .enumerate()
        .map(|(i, p)| CategorizeInput {
            index: i,
            title: p.title_for_cat.clone(),
            channel: Some(p.source_hint.clone()),
            summary: p.summary_for_cat.clone(),
        })
        .collect();

    match categorize(&inputs) {
        Ok(cat_result) => {
            let n = pending.len();
            let mut out = Vec::with_capacity(n);
            let mut seen = HashSet::new();

            for group in &cat_result.categories {
                for &idx in &group.ordered_items {
                    if idx >= n || !seen.insert(idx) {
                        continue;
                    }
                    out.push(multipdf::BundleArticle {
                        section: Some(group.name.clone()),
                        title: pending[idx].title.clone(),
                        content_html: pending[idx].content_html.clone(),
                    });
                }
            }
            for &idx in &cat_result.other {
                if idx >= n || !seen.insert(idx) {
                    continue;
                }
                out.push(multipdf::BundleArticle {
                    section: Some("Other".to_string()),
                    title: pending[idx].title.clone(),
                    content_html: pending[idx].content_html.clone(),
                });
            }
            let unclaimed: Vec<usize> = (0..n).filter(|i| !seen.contains(i)).collect();
            if !unclaimed.is_empty() {
                eprintln!(
                    "Warning: categorization omitted {} article(s); appending to Other",
                    unclaimed.len()
                );
                for idx in unclaimed {
                    out.push(multipdf::BundleArticle {
                        section: Some("Other".to_string()),
                        title: pending[idx].title.clone(),
                        content_html: pending[idx].content_html.clone(),
                    });
                }
            }
            if out.is_empty() {
                eprintln!("Warning: categorization produced no articles; falling back to flat list");
                pending
                    .into_iter()
                    .map(|p| multipdf::BundleArticle {
                        section: p.fallback_section,
                        title: p.title,
                        content_html: p.content_html,
                    })
                    .collect()
            } else {
                out
            }
        }
        Err(e) => {
            eprintln!(
                "Warning: categorization failed ({}); falling back to flat list",
                e
            );
            pending
                .into_iter()
                .map(|p| multipdf::BundleArticle {
                    section: p.fallback_section,
                    title: p.title,
                    content_html: p.content_html,
                })
                .collect()
        }
    }
}

fn run_markdown_dir_mode(
    path: &str,
    output_path: &str,
    summarize: bool,
    pattern: &str,
    limit: Option<usize>,
    page_size: PageSize,
    no_categories: bool,
    config: Option<&AppConfig>,
    cli_no_email: bool,
) {
    let dir_path = PathBuf::from(path);
    if !dir_path.is_dir() {
        eprintln!("error: not a directory: {}", path);
        std::process::exit(1);
    }

    let mut markdown_files = list_markdown_files_flat(&dir_path).unwrap_or_else(|e| {
        eprintln!("error: failed to read directory {}: {}", path, e);
        std::process::exit(1);
    });
    markdown_files.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
    });
    if let Some(limit) = limit {
        markdown_files.truncate(limit);
    }

    if markdown_files.is_empty() {
        eprintln!("error: no markdown files found in {}", path);
        std::process::exit(1);
    }

    let mut pending: Vec<PendingArticle> = Vec::with_capacity(markdown_files.len());
    for file_path in markdown_files {
        let article = markdown_file_to_bundle_article(&file_path, summarize, pattern)
            .unwrap_or_else(|e| {
                eprintln!(
                    "error: failed to read {}: {}",
                    file_path.to_string_lossy(),
                    e
                );
                std::process::exit(1);
            });
        pending.push(PendingArticle {
            title_for_cat: article.title.clone(),
            summary_for_cat: article.title.clone(),
            source_hint: "markdown".to_string(),
            title: article.title,
            content_html: article.content_html,
            fallback_section: None,
        });
    }

    let articles = build_articles(pending, no_categories);

    let bundle_title = dir_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "markdown-bundle".to_string());
    let cover_subtitle = format!(
        "Source: {} • Entries: {}",
        dir_path.to_string_lossy(),
        articles.len()
    );
    match multipdf::generate_pdf_bundle_with_sections(
        &articles,
        output_path,
        &bundle_title,
        &cover_subtitle,
        page_size,
    ) {
        Ok(_) => {
            println!("Wrote {}", output_path);
            maybe_auto_email_pdf(output_path, config, cli_no_email);
        }
        Err(e) => {
            eprintln!("Error: failed to generate PDF: {}", e);
            std::process::exit(1);
        }
    }
}

fn run_stdin_mode(
    output_path: &str,
    summarize: bool,
    pattern: &str,
    page_size: PageSize,
    config: Option<&AppConfig>,
    cli_no_email: bool,
) {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .unwrap_or_else(|e| {
            eprintln!("error: failed to read stdin: {}", e);
            std::process::exit(1);
        });
    if input.trim().is_empty() {
        eprintln!("error: stdin produced no content");
        std::process::exit(1);
    }

    let article = markdown_content_to_bundle_article(&input, "stdin-bundle", summarize, pattern)
        .unwrap_or_else(|e| {
            eprintln!("error: failed to process stdin: {}", e);
            std::process::exit(1);
        });
    let cover_subtitle = "Source: <stdin> • Entries: 1";
    let articles = vec![article];
    match multipdf::generate_pdf_bundle_with_render_options(
        &articles,
        output_path,
        &articles[0].title,
        cover_subtitle,
        page_size,
        false,
        false,
    ) {
        Ok(_) => {
            println!("Wrote {}", output_path);
            maybe_auto_email_pdf(output_path, config, cli_no_email);
        }
        Err(e) => {
            eprintln!("Error: failed to generate PDF: {}", e);
            std::process::exit(1);
        }
    }
}

fn list_markdown_files_flat(dir_path: &Path) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir_path)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(extension) = path.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        if extension.eq_ignore_ascii_case("md") {
            out.push(path);
        }
    }
    Ok(out)
}

fn markdown_file_to_bundle_article(
    path: &Path,
    summarize: bool,
    pattern: &str,
) -> Result<multipdf::BundleArticle, Box<dyn std::error::Error>> {
    let raw_content = fs::read_to_string(path)?;
    let fallback_title = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "untitled".to_string());
    markdown_content_to_bundle_article(&raw_content, &fallback_title, summarize, pattern)
}

fn markdown_content_to_bundle_article(
    raw_markdown: &str,
    fallback_title: &str,
    summarize: bool,
    pattern: &str,
) -> Result<multipdf::BundleArticle, Box<dyn std::error::Error>> {
    let without_frontmatter = markdown::strip_yaml_frontmatter(raw_markdown);
    let title = markdown::extract_first_h1(&without_frontmatter)
        .unwrap_or_else(|| fallback_title.to_string());
    let body_markdown = markdown::strip_first_h1(&without_frontmatter);

    let rendered_html = markdown::markdown_to_html(&body_markdown);
    let content_html = if summarize {
        summarize_content_html(&rendered_html, pattern)?
    } else {
        rendered_html
    };

    Ok(multipdf::BundleArticle {
        section: None,
        title,
        content_html,
    })
}

/// Build a human-friendly, well-sorting default filename:
/// `YYYY-MM-DD (Ddd) <Label> HHMM.pdf` (e.g. `2026-06-15 (Mon) Feeds 1430.pdf`).
/// Date-first so it sorts chronologically under name-sort; 24h compact time
/// because `:` is not filesystem-safe. `summarize` appends " Summary".
fn render_output_path(base_label: &str, summarize: bool, output_dir: Option<String>) -> String {
    let label = if summarize {
        format!("{} Summary", base_label)
    } else {
        base_label.to_string()
    };
    let now = Local::now();
    let filename = format!(
        "{} ({}) {} {}.pdf",
        now.format("%Y-%m-%d"),
        now.format("%a"),
        label,
        now.format("%H%M")
    );
    if let Some(dir) = output_dir {
        Path::new(&dir).join(filename).to_string_lossy().to_string()
    } else {
        filename
    }
}

fn parse_page_size(value: &str) -> PageSize {
    PageSize::parse(value).unwrap_or_else(|| {
        eprintln!(
            "Error: --page-size must be one of: {}",
            PageSize::VALUE_LIST
        );
        std::process::exit(1);
    })
}

/// Resolve a candidate path (absolute, `~/…`, or relative to CWD) to a file,
/// returning the first one that exists. Used to locate `email_pdf.py` next to
/// the binary before falling back to well-known install locations.
fn resolve_first_existing(candidates: &[String]) -> Option<String> {
    for c in candidates {
        let p = Path::new(c);
        if p.is_file() {
            return Some(c.clone());
        }
        if let Some(rest) = c.strip_prefix("~/") {
            if let Ok(home) = std::env::var("HOME") {
                if Path::new(&home).join(rest).is_file() {
                    return Some(format!("{}/{}", home, rest));
                }
            }
        }
    }
    None
}

/// After a successful bundle build, move each included bookmark to Instapaper's
/// archive (`mark_read` endpoint). Failures are logged and do not abort the run
/// — at this point the PDF is already on disk; we just want to clean up the home
/// queue so that the next run doesn't re-pull them.
///
/// Per §2 of the handoff doc: "archive moves happen after a *successful* PDF
/// build, not before." See §8.2 (mark_read only after success); see also §9
/// `mark-read` (success-only invariant).
fn archive_instapaper_success(client: &instapaper::Instapaper, bookmark_ids: &[u64]) {
    let mut ok = 0usize;
    for id in bookmark_ids {
        match client.mark_read(*id) {
            Ok(()) => {
                ok += 1;
            }
            Err(e) => {
                eprintln!("Warn: Instapaper mark_read({}) failed: {}", id, e);
            }
        }
    }
    eprintln!(
        "Instapaper archive: archived {}/{} bookmarks",
        ok,
        bookmark_ids.len()
    );
}

/// Comma-separated addresses auto-email may send to, fixed when the binary is
/// built so that editing rmfeeder.toml can't add a recipient. A build without
/// the variable refuses every address.
const EMAIL_ALLOWLIST: &str = match option_env!("RMFEEDER_EMAIL_ALLOWLIST") {
    Some(list) => list,
    None => "",
};

fn email_allowed(address: &str, allowlist: &str) -> bool {
    let address = address.trim();
    !address.is_empty()
        && allowlist
            .split(',')
            .any(|allowed| allowed.trim().eq_ignore_ascii_case(address))
}

/// After a successful bundle build, send the PDF to the configured recipient
/// using the Python sender script (`email_pdf.py`). A failure NEVER aborts the
/// run — the PDF is already on disk in the outbox — it just prints a warning
/// so an operator can retry by hand.
///
/// Disabled when `email_to` is empty, the recipient isn't in the
/// authorized allowlist, or `--no-email` was passed.
fn maybe_auto_email_pdf(
    output_path: &str,
    config: Option<&AppConfig>,
    cli_no_email: bool,
) {
    if cli_no_email {
        eprintln!("Auto-email: skipped (--no-email)");
        return;
    }
    let to_addr = match config.and_then(|c| c.email_to.clone()).unwrap_or_default() {
        v if !v.trim().is_empty() => v.trim().to_string(),
        _ => {
            eprintln!("Auto-email: skipped (no email_to in config)");
            return;
        }
    };
    if !email_allowed(&to_addr, EMAIL_ALLOWLIST) {
        eprintln!(
            "Auto-email: refusing to send to {to_addr} — not in the allowlist this binary was built with (RMFEEDER_EMAIL_ALLOWLIST)"
        );
        return;
    }

    if !Path::new(output_path).is_file() {
        eprintln!("Auto-email: skipped (PDF not found at {output_path})");
        return;
    }

    // Resolve the sender script: config → next to the executable → the
    // checkout this binary was built from.
    let mut candidates: Vec<String> = Vec::new();
    if let Some(helper) = config.and_then(|c| c.email_helper.clone())
        && !helper.trim().is_empty()
    {
        candidates.push(helper);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("email_pdf.py").to_string_lossy().to_string());
        }
    }
    candidates.push(concat!(env!("CARGO_MANIFEST_DIR"), "/email_pdf.py").to_string());
    let Some(helper) = resolve_first_existing(&candidates) else {
        eprintln!(
            "Auto-email: skipped (email_pdf.py not found; candidates were: {})",
            candidates.join(", ")
        );
        return;
    };

    // Python: config → `python3` on PATH.
    let mut python = config
        .and_then(|c| c.email_python.clone())
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| {
            expand_tilde_path("python3")
                .to_string_lossy()
                .into_owned()
        });
    if !Path::new(&python).is_file() {
        if shutil_which("python3").is_some() {
            python = "python3".to_string();
        } else {
            eprintln!("Auto-email: skipped (no python interpreter; tried {python})");
            return;
        }
    }

    eprintln!("Auto-email: sending {output_path} to {to_addr}");
    let status = std::process::Command::new(&python)
        .arg(&helper)
        .arg("--pdf")
        .arg(output_path)
        .arg("--to")
        .arg(&to_addr)
        .status();

    match status {
        Ok(s) if s.success() => {
            eprintln!("Auto-email: OK (PDF attached and sent to {to_addr})");
        }
        Ok(s) => {
            eprintln!("Auto-email: FAILED (exit {s}); the PDF is in the outbox, re-send by hand");
        }
        Err(e) => {
            eprintln!("Auto-email: FAILED to launch {python} {helper}: {e}; the PDF is in the outbox");
        }
    }
}

fn shutil_which(name: &str) -> Option<String> {
    // We don't want to pull in the `which` crate; on Linux we can look at
    // `$PATH` entries manually for a single call.
    let path_var = std::env::var("PATH").unwrap_or_default();
    path_var.split(':').find_map(|dir| {
        let p = Path::new(dir).join(name);
        if p.is_file() {
            p.to_str().map(|s| s.to_string())
        } else {
            None
        }
    })
}

fn print_usage_and_exit(code: i32) -> ! {
    let mut command = CliArgs::command();
    if code == 0 {
        let mut out = std::io::stdout();
        let _ = command.write_long_help(&mut out);
        let _ = writeln!(&mut out);
    } else {
        let mut err = std::io::stderr();
        let _ = command.write_long_help(&mut err);
        let _ = writeln!(&mut err);
    }
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::{email_allowed, resolve_feed_label};

    #[test]
    fn email_goes_only_to_addresses_on_the_build_time_allowlist() {
        let list = "me@example.org, you@example.org";
        assert!(email_allowed("me@example.org", list));
        assert!(email_allowed(" You@Example.org ", list));
        assert!(!email_allowed("other@example.org", list));
        // Not a substring match, and no smuggling a second recipient.
        assert!(!email_allowed("e@example.org", list));
        assert!(!email_allowed("me@example.org,other@example.org", list));
        // Built without the variable: nothing is allowed.
        assert!(!email_allowed("me@example.org", ""));
        assert!(!email_allowed("", ""));
    }

    const FEED: &str = "https://krebsonsecurity.com/feed/";

    #[test]
    fn prefers_opml_title_over_feed_document_title() {
        assert_eq!(
            resolve_feed_label(Some("Krebs on Security"), Some("KrebsOnSecurity"), FEED).as_deref(),
            Some("Krebs on Security")
        );
    }

    #[test]
    fn falls_back_to_feed_document_title_then_feed_domain() {
        assert_eq!(
            resolve_feed_label(None, Some("KrebsOnSecurity"), FEED).as_deref(),
            Some("KrebsOnSecurity")
        );
        assert_eq!(
            resolve_feed_label(None, None, FEED).as_deref(),
            Some("krebsonsecurity.com")
        );
    }

    #[test]
    fn blank_titles_fall_through_rather_than_skipping_a_tier() {
        // Defence in depth: feeds.rs already drops blank labels, but the tiering
        // must not depend on that -- a blank OPML title should hand off to the
        // feed document title, not skip straight to the domain.
        assert_eq!(
            resolve_feed_label(Some("   "), Some("KrebsOnSecurity"), FEED).as_deref(),
            Some("KrebsOnSecurity")
        );
        assert_eq!(
            resolve_feed_label(Some(""), Some("  "), FEED).as_deref(),
            Some("krebsonsecurity.com")
        );
    }

    #[test]
    fn resolves_to_none_when_no_label_and_no_parseable_host() {
        assert_eq!(resolve_feed_label(None, None, "not a url"), None);
    }

    #[test]
    fn trims_surrounding_whitespace_from_the_chosen_label() {
        assert_eq!(
            resolve_feed_label(Some("  The Intercept  "), None, FEED).as_deref(),
            Some("The Intercept")
        );
    }

    #[test]
    fn domain_fallback_names_the_feed_not_the_article_destination() {
        // An aggregator whose items link out to many sites must still label every
        // article with the aggregator, never with each destination domain.
        assert_eq!(
            resolve_feed_label(None, None, "https://news.ycombinator.com/rss").as_deref(),
            Some("news.ycombinator.com")
        );
    }
}

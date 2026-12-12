# rmfeeder-rs

`rmfeeder` is a Rust-based reading-bundle tool for reMarkable and other PDF readers.
It supports multiple workflows with a shared visual output:
- direct URLs
- local markdown files/directories
- piped markdown from stdin
- RSS/OPML feed workflows
- YouTube Watch Later summaries

All workflows render through the same PDF engine and styling system (cover pages, typography, and TOC/navigation for bundle modes).

---

## ✨ Features

### ✔ URL Reader to PDF
- Single URL mode
- Multi-URL bundle mode
- Optional summary mode with `fabric-ai` (`--summarize`, `--pattern`)

### ✔ Markdown & Stdin Ingestion
- `--markdown <path>` converts one markdown file to a single-entry PDF (no TOC)
- `--markdown-dir <path>` converts a directory of `.md` files to a bundle with TOC
- `--stdin` reads markdown from stdin and renders a single-entry PDF (no TOC)
- Frontmatter stripping for leading YAML blocks (`--- ... ---`)
- H1-based title selection with filename/stdin fallback

### ✔ Feed Workflow (OPML + State)
- `rmfeeder --feeds` extracts recent article URLs from feeds in an OPML file
- Each article is labelled with the feed it came from, in the TOC and on the page
- Local SQLite state avoids re-processing already-seen entries
- Supports full or selective state reset (`--clear-state`, `--clear-feeds-state`, `--clear-yt-state`)
- Articles grouped into thematic sections via `fabric-ai` categorization (skip with `--no-categories`)

### ✔ YouTube Watch Later Workflow
- `rmfeeder --yt-watchlist` reads Watch Later via `yt-dlp`
- Summarizes videos with `fabric-ai` patterns (default `youtube_summary`), from the captions in the language the video is spoken in, with real timestamps
- Summarizes videos over an hour in parts, split at chapter boundaries where possible
- Builds a single reading bundle PDF from summaries
- Videos grouped into thematic sections via `fabric-ai` categorization (skip with `--no-categories`)
- Local SQLite state dedupes already-processed videos

### ✔ Shared Reading-Bundle UX
- Auto cover page with date
- Hyperlinked table of contents
- Per-page navigation footer on every page of every article: **Prev**, **Contents**, **Top**, **Next**
- Footer links are real PDF links, so one tap moves you without paging to the end of an article
- Bottom margin reserves clearance so the footer clears the reader's own UI bar
- Thematic section grouping via `fabric-ai` (feeds, YouTube, markdown-dir, and multi-URL bundles)
- Consistent typography and layout via `styles.css`
- Selectable output targets (`letter` default; e-ink, paper, and iPad presets)
- Human-friendly date-first filenames that sort chronologically on device (`YYYY-MM-DD (Ddd) Label HHMM.pdf`)

### ✔ WeasyPrint Rendering Pipeline
- HTML + CSS to high-quality PDF
- Common renderer across URL, OPML, and YouTube flows

---

## 📦 Installation

### Requirements

- Rust (`rustup`)
- WeasyPrint (`brew install weasyprint`)
- Python 3 and GTK libraries (automatically installed by brew)
- Optional for build, required for summary workflows: `fabric-ai`
- Optional for build, required for YouTube workflow: `yt-dlp`
- macOS, Linux, or WSL

### Summary Workflow Dependencies

`fabric-ai` is not required to compile `rmfeeder`, but it is required for:

- `rmfeeder --summarize`
- `rmfeeder --yt-watchlist` (YouTube Watch Later summaries)

Install with Homebrew:

```bash
brew install fabric-ai
```

Verify installation:

```bash
fabric-ai --version
```

If `fabric-ai` is missing, summary commands will fail at runtime with a process/command-not-found style error.

Thematic grouping uses a custom fabric pattern, `rmfeeder_categorize`, which ships in this repo. Install it into fabric's patterns folder:

```bash
mkdir -p ~/.config/fabric/patterns/rmfeeder_categorize
cp rmfeeder/fabric-patterns/rmfeeder_categorize/system.md ~/.config/fabric/patterns/rmfeeder_categorize/
fabric-ai --readpattern rmfeeder_categorize
```

Without it, categorization fails and the bundle falls back to a flat list.

### YouTube Workflow Dependencies

`yt-dlp` is not required to compile `rmfeeder`, but it is required for:

- `rmfeeder --yt-watchlist`

Install with Homebrew:

```bash
brew install yt-dlp
```

Verify installation:

```bash
yt-dlp --version
```

If `yt-dlp` is missing, `yt_helper` cannot fetch Watch Later entries.

### Build

From inside the crate:

```bash
cd rmfeeder-rs/rmfeeder
cargo build --release
```

---

## 🚀 Usage

Primary entrypoint:

- `rmfeeder` (unified URL/file/feeds/YouTube/markdown/stdin PDF generation)

Compatibility helpers are still available:

- `opml_helper`
- `yt_helper`

### **Configuration**

If a `rmfeeder.toml` file is present, its values become defaults (CLI flags override).
By default, the app looks for config in:
- `$XDG_CONFIG_HOME/rmfeeder/rmfeeder.toml` (when `XDG_CONFIG_HOME` is set)
- otherwise `~/.config/rmfeeder/rmfeeder.toml`

If neither environment path is available, it falls back to `rmfeeder.toml` in the current working directory.
Use `--config` to override the path explicitly.

A leading `~/` expands to `$HOME` in every path setting (`state_db_path`, `feeds_opml_path`, `urls_path`, `output_dir`, `yt_cookies_file`, `email_helper`, `email_python`), the same as in `--config` and `--output`. Relative paths are used as given.

Auto-email (`email_to`) only sends to addresses compiled into the binary. Set them when building, comma-separated: `RMFEEDER_EMAIL_ALLOWLIST="me@example.org" cargo build --release`. A build without it refuses every address.

```toml
state_db_path = "~/.local/share/rmfeeder/rmfeeder_state.sqlite"
feeds_opml_path = "~/.config/rmfeeder/feeds.opml"
urls_path = "urls.txt"
output_dir = "output"
page_size = "letter"
limit = 3
delay = 2
summarize = true
pattern = "summarize"
yt_limit = 10
yt_pattern = "youtube_summary"
yt_delay = 20
yt_cookies_browser = "chrome"
yt_mark_watched_on_success = true
categorize = true
```

#### YouTube pacing (rate-limit protection)

Every `yt-dlp` call rmfeeder makes (watch-list dump, transcript fetch,
mark-watched) carries pacing flags so a run that touches ten-plus videos in
a row does not look like a bot:

- Intra-call: `--sleep-requests 2 --sleep-interval 5` (min 5 s between
  any two requests *within* one yt-dlp call).
- Inter-video: `yt_delay = 20` — a 20 s pause between processing
  consecutive watch-list videos (fetch → mark-watched → *next* fetch).
  This default was raised from 0 because the cadence *between* videos is
  what tripped YouTube's rate limiter; the intra-call flags alone were not
  enough. Set `yt_delay = 0` (or a higher value) to override.

Use a different config path:

```bash
cargo run --bin rmfeeder -- --config ~/.config/rmfeeder/custom.toml --file urls.txt
cargo run --bin rmfeeder -- --config ~/.config/rmfeeder/custom.toml --feeds --limit 5
```

Page size can be selected per-run:

```bash
cargo run --bin rmfeeder -- --page-size rm1 --file urls.txt
cargo run --bin rmfeeder -- --yt-watchlist --page-size rmpp
```

List all available targets:

```bash
cargo run --bin rmfeeder -- --list-targets
```

Supported target values (canonical flags):

| Flag | Dimensions (px) | Intended device / paper |
|---|---:|---|
| `letter` | 2550x3300 | US Letter |
| `rm1` | 1404x1872 | reMarkable 1 |
| `rm2` | 1404x1872 | reMarkable 2 |
| `rmpp` | 1620x2160 | reMarkable Paper Pro |
| `rmpp-move` | 1620x2160 | reMarkable Paper Pro Move |
| `scribe` | 1860x2480 | Kindle Scribe |
| `scribe-colorsoft` | 1980x2640 | Kindle Scribe Colorsoft (B/W) |
| `paperwhite` | 1264x1680 | Kindle Paperwhite |
| `supernote-a5x` | 1920x2560 | Supernote A5X |
| `supernote-a5x2` | 1920x2560 | Supernote A5X2 |
| `supernote-a6x` | 1404x1872 | Supernote A6X |
| `supernote-a6x2` | 1404x1872 | Supernote A6X2 |
| `boox-go103` | 1860x2480 | Boox Go 10.3 |
| `boox-noteair` | 1860x2480 | Boox Note Air |
| `boox-noteair4c` | 1860x2480 | Boox Note Air4 C |
| `boox-noteair4c-color` | 930x1240 | Boox Note Air4 C color layer |
| `boox-notemax` | 2400x3200 | Boox Note Max |
| `a6` | 1240x1748 | ISO A6 paper |
| `a5` | 1748x2480 | ISO A5 paper |
| `a4` | 2480x3508 | ISO A4 paper |
| `ipad11` | 1668x2420 | iPad Pro 11-inch |
| `ipad13` | 2064x2752 | iPad Pro 13-inch |

Notable aliases:

- `kindle-paperwhite`, `kpw` map to `paperwhite`
- `rmppm` maps to `rmpp-move`
- `A6`, `A5`, and `A4` are accepted (case-insensitive parsing)

Generate sample outputs for every target:

```bash
./scripts/render-target-samples.sh
```

This writes predictable PDFs to `test-output/targets/<flag>.pdf`.

### **Default Output Filenames**

If `--output` is not provided, filenames are human-readable and date-first so they
sort chronologically on e-readers (Kindle Scribe / reMarkable) under either Name or
Recent sort. The pattern is:

```
YYYY-MM-DD (Ddd) <Label> [Summary] HHMM.pdf
```

- Date-first (`YYYY-MM-DD`) sorts chronologically under name-sort and reads naturally.
- `(Ddd)` is the 3-letter weekday (e.g. `Mon`).
- Time is 24-hour, compact `HHMM` (no `:` — not filesystem-safe).
- `Summary` is inserted only when `--summarize` is used.

Label by source mode:

| Source | Label | Example |
|---|---|---|
| Single URL | `Article` | `2026-06-15 (Mon) Article 0905.pdf` |
| Multiple URLs / `--file` | `URLs` | `2026-06-15 (Mon) URLs 0700.pdf` |
| `--feeds` | `Feeds` | `2026-06-15 (Mon) Feeds 1430.pdf` |
| `--feeds --summarize` | `Feeds Summary` | `2026-06-15 (Mon) Feeds Summary 1430.pdf` |
| `--yt-watchlist` | `YT Watchlist` | `2026-06-15 (Mon) YT Watchlist 0815.pdf` |
| `--markdown` / `--stdin` | `Note` | `2026-06-15 (Mon) Note 1907.pdf` |
| `--markdown-dir` | `Notes` | `2026-06-15 (Mon) Notes 1830.pdf` |
| `yt_helper` (legacy helper) | `YT Watchlist` | `2026-06-15 (Mon) YT Watchlist 0815.pdf` |

`--yt-watchlist` is inherently summary-driven, so it never adds a redundant `Summary`.

`--output` always overrides default naming.

### **Unified Source Selection**

Choose exactly one source mode per run:

```bash
# Direct URLs
cargo run --bin rmfeeder -- "https://example.com/a" "https://example.com/b"

# URLs from file
cargo run --bin rmfeeder -- --file urls.txt

# OPML feeds (defaults to ~/.config/rmfeeder/feeds.opml)
cargo run --bin rmfeeder -- --feeds

# OPML feeds using an explicit OPML path
cargo run --bin rmfeeder -- --feeds-file feeds.opml

# YouTube Watch Later summaries
cargo run --bin rmfeeder -- --yt-watchlist

# Single markdown file
cargo run --bin rmfeeder -- --markdown notes.md

# Markdown directory bundle
cargo run --bin rmfeeder -- --markdown-dir notes/

# Markdown from stdin
cat notes.md | cargo run --bin rmfeeder -- --stdin
```

Source selectors are mutually exclusive:

- direct URL args (`<url1> [url2] ...`)
- `--file <path>`
- `--feeds` or `--feeds-file <feeds.opml>`
- `--yt-watchlist`
- `--markdown <path>`
- `--markdown-dir <path>`
- `--stdin`

If multiple source selectors are provided together, `rmfeeder` exits with:

`error: conflicting source flags: <source-a> and <source-b> cannot be used together`

Source-specific options:

- `--limit N` sets both feeds and YouTube limits together
- `--limit N` also limits `--markdown-dir` file count (alphabetical order)
- `--yt-limit N` overrides only YouTube limit
- `--yt-pattern <name>` sets YouTube summary pattern (default `youtube_summary`)
- `--cookies-from-browser <name>` selects browser/profile for YouTube auth
- `--no-mark-watched` disables YouTube mark-watched side effects
- `--no-categories` skips `fabric-ai` thematic grouping; produces a flat bundle

State behavior:

- `--clear-state` resets the full state DB (`~/.local/share/rmfeeder/rmfeeder_state.sqlite`)
- `--clear-feeds-state` clears only feed article entries (leaves YouTube state intact)
- `--clear-yt-state` clears only YouTube entries (leaves feed state intact)
- seen-item skips log as `already seen, skipping item: ...`
- feed items retain OPML section grouping in the TOC
- YouTube items are grouped under `YouTube Watchlist`

Feed attribution:

Feed articles are labelled with their originating feed, mirroring how `--yt-watchlist` labels videos with their channel. The feed name is appended to the article title, so it appears in both the table of contents and the article heading, and a `Feed:` line is rendered above the source URL:

```
Contents
  NEWS
  - Tesla recalls 12,000 cars (Seattle Times)
  - The case against LLM agents (Krebs on Security)

--- article page ---
Tesla recalls 12,000 cars (Seattle Times)

Feed: Seattle Times
Source: https://www.seattletimes.com/business/...
```

The feed name is resolved in this order:

1. the `title` (or `text`) attribute on the feed's OPML outline -- the name as curated in your reader
2. the title the feed document advertises for itself (reduced to plain text if the feed declares an HTML title)
3. the feed URL's domain

That last tier reads the *feed* URL rather than the article's, so an aggregator feed that links out to many sites still labels all of its articles with the aggregator instead of naming each destination.

The OPML section (the enclosing folder) is a separate axis and still drives TOC grouping. Feed articles now show the `Source:` line whether or not `--summarize` is used; previously it appeared only when summarizing. Direct URL and `--file` inputs are unaffected -- they have no feed to name.

The feed name is display only: thematic categorization still sees the unlabelled title, so publisher names cannot pull the LLM toward publisher-shaped sections.

To see this on a device, `./scripts/render-feed-titles-sample.sh` renders a three-feed sample for `scribe-colorsoft` and `rm2` (pass target names as arguments to override). It uses its own throwaway OPML and state DB, so it never marks anything in your real seen-item state.

### **Single Article**

```bash
cargo run --bin rmfeeder -- "https://en.wikipedia.org/wiki/Rust_(programming_language)"
```

Produces a human-friendly date-first filename like:

```
2026-06-15 (Mon) Article 0905.pdf
```

To set a custom filename:

```bash
cargo run --bin rmfeeder -- --output article.pdf "https://en.wikipedia.org/wiki/Rust_(programming_language)"
```

To generate a summary instead of the full article:

```bash
cargo run --bin rmfeeder -- --summarize "https://en.wikipedia.org/wiki/Rust_(programming_language)"
```

Note: `--summarize` requires `fabric-ai` to be installed and available on your `PATH`.

Single-article summary defaults to a filename with `Summary` in the label:

```
2026-06-15 (Mon) Article Summary 0905.pdf
```

Use a different fabric pattern:

```bash
cargo run --bin rmfeeder -- --summarize --pattern extract_wisdom "https://en.wikipedia.org/wiki/Rust_(programming_language)"
```

---

### **Multi-Article Bundle**

```bash
cargo run --bin rmfeeder -- "https://example.com/article1" "https://example.com/article2"
```

Optional delay between fetches (in seconds):

```bash
cargo run --bin rmfeeder -- --delay 2 "https://example.com/article1" "https://example.com/article2"
```

`--output` always overrides default naming. See the Default Output Filenames section above for the full naming scheme.

Produces a multi-page PDF with:

- Cover page  
- Table of contents  
- Article #1  
- Article #2  
- A navigation footer at the bottom of every article page  

The footer carries up to four links, and only ever shows the ones that lead somewhere:

| Link | Goes to |
|---|---|
| ◀ Prev | first page of the previous article (omitted on the first article) |
| ≡ Contents | this article's own entry in the table of contents |
| ▲ Top | first page of the article you are reading |
| Next ▶ | first page of the next article (omitted on the last article) |

It is rendered as a running element painted into each page's bottom margin, so it
repeats on continuation pages without being part of the article text. The margin also
reserves 15mm below the footer so device chrome -- like the reMarkable bar that appears
after you follow a link -- does not cover it.

See `docs/ARTICLE_NAVIGATION_SPEC.md` for the design and the WeasyPrint details.

---

## 🗂 Project Structure

```
rmfeeder/
  src/
    lib.rs
    main.rs
    fetcher.rs
    extractor.rs
    feeds.rs           (OPML parsing + feed fetching)
    youtube.rs         (yt-dlp integration + summary rendering)
    categorize.rs      (fabric-ai thematic grouping)
    state.rs           (SQLite seen-item deduplication)
    markdown.rs
    multipdf.rs
    pdf.rs
    epub.rs            (unused for now)
    xhtml.rs
    xhtml_sanitize.rs
  styles.css
  Cargo.toml
  testdata/
    nav-sample/           (3-article bundle for tap-testing the nav footer)
docs/                     (feature specs, one per major feature)
scripts/
  render-nav-sample.sh    (renders the nav sample at colorsoft, rm2, and a6)
  render-feed-titles-sample.sh  (renders the feed-attribution sample; isolated state DB)
  render-target-samples.sh
testdata/
  target-sample.md        (source for the output-target sample renders)
```

---

## 📄 License

MIT

---

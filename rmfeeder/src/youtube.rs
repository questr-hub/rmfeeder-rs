use std::process::{Command, Stdio};

use pulldown_cmark::{Options, Parser, html};
use serde::Deserialize;

use crate::article_provenance_html;
use crate::attach_yt_throttle;
use crate::{YtCookies, run_fabric, transcript};

const WATCH_LATER_URL: &str = "https://www.youtube.com/playlist?list=WL";

/// What a YouTube item's origin line is called, the counterpart to `Feed` for
/// RSS articles.
pub const CHANNEL_LABEL: &str = "Channel";

#[derive(Debug, Clone)]
pub struct YtVideo {
    pub title: String,
    pub url: String,
    pub channel_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct YtPlaylist {
    entries: Vec<YtEntry>,
}

#[derive(Debug, Deserialize)]
struct YtEntry {
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    webpage_url: Option<String>,
    url: Option<String>,
    id: Option<String>,
}

pub fn fetch_watch_later(
    cookies: &YtCookies,
) -> Result<Vec<YtVideo>, Box<dyn std::error::Error>> {
    let mut cmd = Command::new("yt-dlp");
    attach_yt_throttle(&mut cmd);
    cookies.apply(&mut cmd);
    let output = cmd
        .arg("--flat-playlist")
        .arg("--dump-single-json")
        .arg(WATCH_LATER_URL)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("yt-dlp failed: {}", stderr.trim()).into());
    }

    let payload = String::from_utf8_lossy(&output.stdout);
    let playlist: YtPlaylist = serde_json::from_str(&payload)?;

    let mut out = Vec::new();
    for entry in playlist.entries {
        let channel_name = resolve_channel_name(&entry);
        let url = resolve_video_url(&entry);
        let title = entry.title.unwrap_or_else(|| "Untitled Video".to_string());
        if let Some(url) = url {
            out.push(YtVideo {
                title,
                url,
                channel_name,
            });
        }
    }
    Ok(out)
}

pub fn summary_text_to_html(
    summary_text: &str,
    url: &str,
    channel_name: Option<&str>,
) -> String {
    article_provenance_html(
        channel_name.map(|name| (CHANNEL_LABEL, name)),
        url,
        &markdown_to_html(summary_text),
    )
}

pub fn summarize_watch_video(
    url: &str,
    pattern: &str,
    channel_name: Option<&str>,
) -> Result<String, Box<dyn std::error::Error>> {
    let summary_markdown = fetch_video_summary_text(url, pattern)?;
    Ok(article_provenance_html(
        channel_name.map(|name| (CHANNEL_LABEL, name)),
        url,
        &markdown_to_html(&summary_markdown),
    ))
}

pub fn mark_watched(cookies: &YtCookies, url: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut cmd = Command::new("yt-dlp");
    attach_yt_throttle(&mut cmd);
    cookies.apply(&mut cmd);
    let output = cmd
        .arg("--mark-watched")
        .arg("--skip-download")
        .arg("--no-warnings")
        .arg("--quiet")
        .arg(url)
        .stderr(Stdio::piped())
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("yt-dlp mark-watched failed: {}", stderr.trim()).into());
    }
    Ok(())
}

fn resolve_video_url(entry: &YtEntry) -> Option<String> {
    if let Some(url) = &entry.webpage_url {
        return Some(url.clone());
    }
    if let Some(url) = &entry.url {
        if url.starts_with("http://") || url.starts_with("https://") {
            return Some(url.clone());
        }
        return Some(format!("https://www.youtube.com/watch?v={}", url));
    }
    entry
        .id
        .as_ref()
        .map(|id| format!("https://www.youtube.com/watch?v={}", id))
}

fn resolve_channel_name(entry: &YtEntry) -> Option<String> {
    if let Some(channel) = entry.channel.as_deref().map(str::trim)
        && !channel.is_empty()
    {
        return Some(channel.to_string());
    }
    if let Some(uploader) = entry.uploader.as_deref().map(str::trim)
        && !uploader.is_empty()
    {
        return Some(uploader.to_string());
    }
    None
}

/// Most transcript tokens sent to the model at once. Well inside a 64k context,
/// because the model cites times less reliably as the transcript gets longer.
const MAX_PART_TOKENS: usize = 20_000;

/// Summarizes a video from its own captions. A long video is summarized in
/// parts, shown in order under their own headings.
pub fn fetch_video_summary_text(
    url: &str,
    pattern: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let transcript = transcript::fetch(url)?;
    let parts = transcript.parts(MAX_PART_TOKENS);
    if let [whole] = &parts[..] {
        return Ok(whole.restore_timestamps(&run_fabric(pattern, &whole.text())?));
    }

    let total = parts.len();
    let mut summaries = Vec::with_capacity(total);
    for (i, part) in parts.iter().enumerate() {
        let n = i + 1;
        eprintln!("Summarizing part {n} of {total}");
        let summary = run_fabric(
            pattern,
            &format!(
                "This is part {n} of {total} of a long video's transcript. Summarize this part \
                 in at most 500 words.\n\n{}",
                part.text()
            ),
        )?;
        summaries.push(format!(
            "# Part {n} of {total}, from {}\n\n{}",
            transcript::timestamp(part.start_secs()),
            part.restore_timestamps(&summary)
        ));
    }
    Ok(summaries.join("\n\n"))
}

fn markdown_to_html(input: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);

    let parser = Parser::new_ext(input, options);
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
}

#[cfg(test)]
mod tests {
    use super::{YtEntry, markdown_to_html, resolve_channel_name, resolve_video_url};

    #[test]
    fn resolves_video_url_in_priority_order() {
        let entry = YtEntry {
            title: Some("One".to_string()),
            channel: None,
            uploader: None,
            webpage_url: Some("https://youtube.com/watch?v=web".to_string()),
            url: Some("vid".to_string()),
            id: Some("id".to_string()),
        };
        assert_eq!(
            resolve_video_url(&entry).as_deref(),
            Some("https://youtube.com/watch?v=web")
        );

        let entry = YtEntry {
            title: None,
            channel: None,
            uploader: None,
            webpage_url: None,
            url: Some("abc123".to_string()),
            id: None,
        };
        assert_eq!(
            resolve_video_url(&entry).as_deref(),
            Some("https://www.youtube.com/watch?v=abc123")
        );

        let entry = YtEntry {
            title: None,
            channel: None,
            uploader: None,
            webpage_url: None,
            url: None,
            id: Some("id456".to_string()),
        };
        assert_eq!(
            resolve_video_url(&entry).as_deref(),
            Some("https://www.youtube.com/watch?v=id456")
        );
    }

    #[test]
    fn markdown_conversion_emits_expected_html() {
        let html = markdown_to_html("## Title\n\n- item");
        assert!(html.contains("<h2>Title</h2>"));
        assert!(html.contains("<li>item</li>"));
    }

    #[test]
    fn resolves_channel_name_preferring_channel_then_uploader() {
        let entry = YtEntry {
            title: None,
            channel: Some("  Channel Name ".to_string()),
            uploader: Some("Uploader Name".to_string()),
            webpage_url: None,
            url: None,
            id: None,
        };
        assert_eq!(
            resolve_channel_name(&entry).as_deref(),
            Some("Channel Name")
        );

        let entry = YtEntry {
            title: None,
            channel: Some("   ".to_string()),
            uploader: Some("Uploader Name".to_string()),
            webpage_url: None,
            url: None,
            id: None,
        };
        assert_eq!(
            resolve_channel_name(&entry).as_deref(),
            Some("Uploader Name")
        );
    }
}

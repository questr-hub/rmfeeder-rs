//! Fetches a YouTube video's own captions and shapes them for an LLM.
//!
//! rmfeeder reads the captions itself rather than through `fabric-ai -y`
//! because fabric can't tell which language a video is spoken in, and its
//! plain transcript carries no timestamps for the summary to cite.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

use serde::Deserialize;

use crate::attach_yt_throttle;

type Error = Box<dyn std::error::Error>;

/// Seconds of speech that share one timestamp. Captions change every couple
/// of seconds; stamping each one would add about a third to the transcript.
const BLOCK_SECS: u64 = 30;

/// Longest stretch of video summarized in one request. Part times count from
/// the part's start, so this keeps them under an hour: past that, the model
/// tends to drop the hour when it copies a time.
const MAX_PART_SECS: u64 = 3600;

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub start_secs: u64,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Chapter {
    pub start_time: f64,
}

#[derive(Debug)]
pub struct Transcript {
    pub blocks: Vec<Block>,
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Deserialize)]
struct VideoInfo {
    language: Option<String>,
    chapters: Option<Vec<Chapter>>,
    #[serde(default)]
    automatic_captions: HashMap<String, serde::de::IgnoredAny>,
}

#[derive(Debug, Deserialize)]
struct Captions {
    #[serde(default)]
    events: Vec<CaptionEvent>,
}

#[derive(Debug, Deserialize)]
struct CaptionEvent {
    #[serde(rename = "tStartMs", default)]
    start_ms: u64,
    #[serde(default)]
    segs: Vec<CaptionSegment>,
}

#[derive(Debug, Deserialize)]
struct CaptionSegment {
    #[serde(default)]
    utf8: String,
}

/// Removed on drop, so a failed fetch leaves nothing behind.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!("rmfeeder-yt-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn fetch(url: &str) -> Result<Transcript, Error> {
    let dir = TempDir::new()?;

    let mut cmd = Command::new("yt-dlp");
    attach_yt_throttle(&mut cmd);
    let info_json = run(cmd.args(["--skip-download", "--no-playlist", "--dump-single-json", "--"]).arg(url))?;
    let info: VideoInfo = serde_json::from_slice(&info_json)?;
    let track = original_track(info.language.as_deref(), info.automatic_captions.keys())
        .ok_or("video has no captions in its original language")?;

    // Reusing the saved info means YouTube is asked for one caption file and
    // nothing else. `-all` clears any --sub-langs from the user's yt-dlp config.
    let info_path = dir.0.join("info.json");
    std::fs::write(&info_path, &info_json)?;
    let mut cmd = Command::new("yt-dlp");
    attach_yt_throttle(&mut cmd);
    run(cmd
        .args(["--skip-download", "--write-auto-subs", "--sub-format", "json3"])
        .arg(format!("--sub-langs=-all,{track}"))
        .arg("--load-info-json")
        .arg(&info_path)
        .arg("-o")
        .arg(dir.0.join("captions.%(ext)s")))?;

    let captions_path = dir.0.join(format!("captions.{track}.json3"));
    let captions = std::fs::read(&captions_path)
        .map_err(|e| format!("yt-dlp wrote no {track} captions: {e}"))?;
    let blocks = parse_captions(&captions)?;
    if blocks.is_empty() {
        return Err(format!("{track} captions are empty").into());
    }

    Ok(Transcript { blocks, chapters: info.chapters.unwrap_or_default() })
}

fn run(cmd: &mut Command) -> Result<Vec<u8>, Error> {
    let output = cmd.output().map_err(|e| format!("could not run yt-dlp: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("yt-dlp failed: {}", stderr.trim()).into());
    }
    Ok(output.stdout)
}

/// Picks the caption track for the language the video is spoken in.
///
/// A dubbed video has an `-orig` track for every dub, so `-orig` alone doesn't
/// identify the original. Tracks without `-orig` are machine translations,
/// which YouTube answers with HTTP 429 (yt-dlp#13831), so they are never used.
fn original_track<'a>(
    language: Option<&str>,
    tracks: impl Iterator<Item = &'a String>,
) -> Option<&'a str> {
    let mut originals: Vec<&str> = tracks.map(String::as_str).filter(|t| t.ends_with("-orig")).collect();
    originals.sort_unstable();

    let Some(language) = language else {
        // Without a language, only a lone track is certain to be the original.
        return match originals[..] {
            [only] => Some(only),
            _ => None,
        };
    };
    let base = |tag: &str| tag.split('-').next().unwrap_or_default().to_ascii_lowercase();
    let find = |wanted: String| originals.iter().copied().find(|t| t.eq_ignore_ascii_case(&wanted));

    find(format!("{language}-orig"))
        .or_else(|| find(format!("{}-orig", base(language))))
        .or_else(|| originals.iter().copied().find(|t| base(t) == base(language)))
}

fn parse_captions(json: &[u8]) -> Result<Vec<Block>, Error> {
    let captions: Captions = serde_json::from_slice(json)?;
    let mut blocks: Vec<Block> = Vec::new();
    for event in captions.events {
        let text: String = event.segs.iter().map(|s| s.utf8.as_str()).collect();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        let start_secs = event.start_ms / 1000;
        match blocks.last_mut() {
            Some(block) if start_secs < block.start_secs + BLOCK_SECS => {
                block.text.push(' ');
                block.text.push_str(&text);
            }
            _ => blocks.push(Block { start_secs, text }),
        }
    }
    Ok(blocks)
}

/// Tokens a block's `[HH:MM:SS]` can take.
const STAMP_TOKENS: usize = 12;

/// Rough token count, erring high: about 4 characters per token for ASCII,
/// and one token per character for everything else.
fn estimated_tokens(text: &str) -> usize {
    let ascii = text.bytes().filter(u8::is_ascii).count();
    ascii / 4 + text.chars().filter(|c| !c.is_ascii()).count() + 1
}

pub fn timestamp(secs: u64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Reads an `HH:MM:SS` at the start of `text`.
fn leading_timestamp(text: &str) -> Option<u64> {
    let bytes = text.as_bytes().get(..8)?;
    let mut secs = 0;
    for (i, field) in bytes.chunks(3).enumerate() {
        if !field[..2].iter().all(u8::is_ascii_digit) || (i < 2 && field[2] != b':') {
            return None;
        }
        secs = secs * 60 + u64::from(field[0] - b'0') * 10 + u64::from(field[1] - b'0');
    }
    Some(secs)
}

/// A stretch of the transcript that is summarized in one request. Its times
/// count from its own start.
#[derive(Debug, PartialEq)]
pub struct Part<'a> {
    blocks: &'a [Block],
}

impl Part<'_> {
    pub fn start_secs(&self) -> u64 {
        self.blocks.first().map_or(0, |b| b.start_secs)
    }

    pub fn text(&self) -> String {
        self.blocks
            .iter()
            .map(|b| format!("[{}] {}\n", timestamp(b.start_secs - self.start_secs()), b.text))
            .collect()
    }

    /// Turns the part-relative times in a summary into times in the video. A
    /// time that isn't in the transcript was made up or miscopied, and
    /// becomes `?`.
    pub fn restore_timestamps(&self, summary: &str) -> String {
        let mut out = String::with_capacity(summary.len());
        let mut rest = summary;
        while let Some(c) = rest.chars().next() {
            if let Some(relative) = leading_timestamp(rest) {
                let secs = relative + self.start_secs();
                if self.blocks.iter().any(|b| b.start_secs == secs) {
                    out.push_str(&timestamp(secs));
                } else {
                    out.push('?');
                }
                rest = &rest[8..];
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        out
    }
}

impl Transcript {
    /// Divides the transcript into parts of at most `max_tokens` and an hour
    /// each. Parts end at a chapter boundary where one fits, and otherwise
    /// between blocks.
    pub fn parts(&self, max_tokens: usize) -> Vec<Part<'_>> {
        let mut parts = Vec::new();
        let mut rest = 0..self.blocks.len();
        while !rest.is_empty() {
            let start = rest.start;
            let part_start = self.blocks[start].start_secs;
            let mut end = start;
            let mut tokens = 0;
            while end < rest.end {
                let block = &self.blocks[end];
                tokens += estimated_tokens(&block.text) + STAMP_TOKENS;
                let fits = tokens <= max_tokens && block.start_secs < part_start + MAX_PART_SECS;
                if !fits && end > start {
                    break;
                }
                end += 1;
            }
            if end < rest.end {
                // Prefer the last chapter start in the second half of the part.
                let half = start + (end - start).div_ceil(2);
                end = (half..=end).rev().find(|&b| b > start && self.chapter_starts_at(b)).unwrap_or(end);
            }
            parts.push(Part { blocks: &self.blocks[start..end] });
            rest.start = end;
        }
        parts
    }

    fn chapter_starts_at(&self, block: usize) -> bool {
        let from = self.blocks[block].start_secs;
        let to = self.blocks.get(block + 1).map_or(from + BLOCK_SECS, |b| b.start_secs);
        self.chapters.iter().any(|c| (from..to).contains(&(c.start_time as u64)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(language: Option<&str>, tracks: &[&str]) -> Option<String> {
        let tracks: Vec<String> = tracks.iter().map(|t| t.to_string()).collect();
        original_track(language, tracks.iter()).map(str::to_string)
    }

    fn transcript(blocks: usize, words_each: usize, chapters: &[u64]) -> Transcript {
        Transcript {
            blocks: (0..blocks)
                .map(|i| Block { start_secs: i as u64 * 30, text: "word ".repeat(words_each) })
                .collect(),
            chapters: chapters.iter().map(|&s| Chapter { start_time: s as f64 }).collect(),
        }
    }

    #[test]
    fn dubbed_video_uses_the_spoken_language_not_a_dub() {
        let dubs = ["ar-orig", "bn-orig", "de-DE-orig", "en-orig", "pt-BR-orig", "en", "ar"];
        assert_eq!(pick(Some("en-US"), &dubs).as_deref(), Some("en-orig"));
        assert_eq!(pick(Some("de"), &dubs).as_deref(), Some("de-DE-orig"));
        assert_eq!(pick(Some("pt-BR"), &dubs).as_deref(), Some("pt-BR-orig"));
    }

    #[test]
    fn never_falls_back_to_a_dub_or_a_translation() {
        assert_eq!(pick(Some("en"), &["en", "ar-orig"]), None);
        assert_eq!(pick(None, &["ar-orig", "en-orig"]), None);
        assert_eq!(pick(None, &["ko-orig", "en"]).as_deref(), Some("ko-orig"));
    }

    #[test]
    fn captions_group_into_stamped_blocks() {
        let json = br#"{"events":[
            {"tStartMs":0,"id":1},
            {"tStartMs":100,"segs":[{"utf8":"Hello"},{"utf8":" there"}]},
            {"tStartMs":2000,"segs":[{"utf8":"\n"}]},
            {"tStartMs":29000,"segs":[{"utf8":"still here"}]},
            {"tStartMs":3725000,"segs":[{"utf8":"later"}]}]}"#;
        let blocks = parse_captions(json).unwrap();
        assert_eq!(
            Part { blocks: &blocks }.text(),
            "[00:00:00] Hello there still here\n[01:02:05] later\n"
        );
    }

    #[test]
    fn short_transcript_stays_whole() {
        let t = transcript(10, 20, &[60, 120]);
        assert_eq!(t.parts(10_000), [Part { blocks: &t.blocks }]);
    }

    #[test]
    fn long_transcript_splits_without_losing_text_or_exceeding_the_limits() {
        for chapters in [&[][..], &[900, 1500, 2400][..]] {
            let t = transcript(400, 80, chapters);
            let parts = t.parts(4_000);
            let rejoined: Vec<Block> = parts.iter().flat_map(|p| p.blocks.to_vec()).collect();
            assert_eq!(rejoined, t.blocks);
            assert!(parts.iter().all(|p| estimated_tokens(&p.text()) <= 4_000));
        }
        // 400 blocks of 30 s is 3 h 20 min.
        assert_eq!(transcript(400, 1, &[]).parts(1_000_000).len(), 4);
    }

    #[test]
    fn long_transcript_splits_at_a_chapter_when_one_fits() {
        // The second chapter starts at block 80, 40 minutes in.
        let t = transcript(200, 1, &[0, 2400]);
        assert_eq!(t.parts(1_000_000)[1].start_secs(), 2400);
    }

    #[test]
    fn times_are_restored_and_invented_ones_are_marked() {
        let t = transcript(200, 1, &[]);
        let parts = t.parts(1_000_000);
        assert!(parts[1].text().starts_with("[00:00:00]"));
        assert_eq!(
            parts[1].restore_timestamps("- **[00:00:30]** caf\u{e9} [00:00:31], 12:30"),
            "- **[01:00:30]** caf\u{e9} [?], 12:30"
        );
    }

    #[test]
    fn an_oversized_block_still_makes_progress() {
        assert_eq!(transcript(3, 500, &[]).parts(10).len(), 3);
    }
}

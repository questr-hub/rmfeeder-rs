use dom_smoothie::{Article, Config, Readability};

pub fn extract_article(html: &str, url: Option<&str>) -> Option<Article> {
    if html.trim_start().starts_with("%PDF-")
        || html.chars().filter(|&c| c == '\u{FFFD}').count() > 64
    {
        return None;
    }
    let cfg = Config::default();
    let mut rdr = Readability::new(html, url, Some(cfg)).ok()?;
    rdr.parse().ok()
}
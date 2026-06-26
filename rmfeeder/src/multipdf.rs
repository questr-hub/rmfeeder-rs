use std::error::Error;
use std::fs::write;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::{PageSize, escape_html, extractor, fetcher, summarize_html, temp_html_path};
use reqwest::StatusCode;

const BASE_CSS: &str = include_str!("../styles.css");

#[derive(Debug, Clone)]
pub struct BundleArticle {
    pub section: Option<String>,
    pub title: String,
    pub content_html: String,
}

pub fn generate_multi_pdf(
    urls: &[String],
    output_path: &str,
    delay_secs: u64,
    summarize: bool,
    pattern: &str,
    page_size: PageSize,
) -> Result<(), Box<dyn Error>> {
    let mut articles: Vec<BundleArticle> = Vec::new();

    // -------- Fetch + extract articles --------
    for url in urls {
        eprintln!("Fetching {}", url);
        let normalized = match fetcher::normalize_url(url) {
            Ok(value) => value,
            Err(e) => {
                eprintln!("Skipping {}: invalid URL: {}", url, e);
                continue;
            }
        };

        let html = match fetcher::fetch_html(&normalized) {
            Ok(body) => body,
            Err(e) => {
                if let Some(status) = e.status() {
                    if status == StatusCode::FORBIDDEN {
                        eprintln!("Skipping {}: got 403 Forbidden", url);
                    } else {
                        eprintln!("Skipping {}: HTTP {}", url, status);
                    }
                } else {
                    eprintln!("Skipping {}: request error: {}", url, e);
                }
                continue;
            }
        };

        let article = match extractor::extract_article(&html, Some(&normalized)) {
            Some(value) => value,
            None => {
                eprintln!("Skipping {}: extraction failed", url);
                continue;
            }
        };

        let title = article.title;
        let content_html = if summarize {
            match summarize_html(article.content.as_ref(), &normalized, pattern) {
                Ok(value) => value,
                Err(e) => {
                    eprintln!("Skipping {}: summary failed: {}", url, e);
                    continue;
                }
            }
        } else {
            article.content.to_string()
        };
        articles.push(BundleArticle {
            section: None,
            title,
            content_html,
        });

        if delay_secs > 0 {
            thread::sleep(Duration::from_secs(delay_secs));
        }
    }

    generate_pdf_bundle_with_sections(
        &articles,
        output_path,
        "rmfeeder ::<br>Reading Bundle",
        "Collected Articles",
        page_size,
    )
}

pub fn generate_pdf_bundle(
    articles: &[(String, String)],
    output_path: &str,
    cover_title: &str,
    cover_subtitle: &str,
    page_size: PageSize,
) -> Result<(), Box<dyn Error>> {
    let mapped: Vec<BundleArticle> = articles
        .iter()
        .map(|(title, content_html)| BundleArticle {
            section: None,
            title: title.clone(),
            content_html: content_html.clone(),
        })
        .collect();
    generate_pdf_bundle_with_sections(&mapped, output_path, cover_title, cover_subtitle, page_size)
}

pub fn generate_pdf_bundle_with_sections(
    articles: &[BundleArticle],
    output_path: &str,
    cover_title: &str,
    cover_subtitle: &str,
    page_size: PageSize,
) -> Result<(), Box<dyn Error>> {
    generate_pdf_bundle_with_render_options(
        articles,
        output_path,
        cover_title,
        cover_subtitle,
        page_size,
        true,
        true,
    )
}

pub fn generate_pdf_bundle_with_render_options(
    articles: &[BundleArticle],
    output_path: &str,
    cover_title: &str,
    cover_subtitle: &str,
    page_size: PageSize,
    include_toc: bool,
    include_article_nav: bool,
) -> Result<(), Box<dyn Error>> {
    if articles.is_empty() {
        return Err("No articles fetched".into());
    }

    let full_html = build_bundle_html(
        articles,
        cover_title,
        cover_subtitle,
        page_size,
        include_toc,
        include_article_nav,
    );

    let tmp_html = temp_html_path("rmfeeder_multi_tmp");
    write(&tmp_html, full_html)?;

    // -------- Generate PDF via WeasyPrint --------
    let status = Command::new("weasyprint")
        .arg(&tmp_html)
        .arg(output_path)
        .status()?;

    let _ = std::fs::remove_file(&tmp_html);

    if !status.success() {
        return Err("WeasyPrint PDF generation failed".into());
    }

    Ok(())
}

/// Render one footer navigation link. Kept tiny and single-sourced so the four call
/// sites in `build_article_nav` cannot drift in markup shape (an earlier test had to
/// guard against exactly that class-attribute skew).
fn nav_anchor(class: &str, href: &str, label: &str) -> String {
    format!("<a class=\"nav-link {class}\" href=\"{href}\">{label}</a>")
}

/// Build the per-article navigation footer: Prev / Contents / Top / Next.
///
/// Links are emitted only when their target exists (no Prev on the first article, no
/// Next on the last), so a dead tap -- which costs a full e-ink refresh -- can never
/// happen. Glyphs are solid triangles (U+25C0/25B6/25B2) plus a list mark (U+2261);
/// they have no color-emoji form and stay legible on monochrome rm2 as well as the
/// color Colorsoft. `idx` is 0-based; article anchors are 1-based (`article-{idx+1}`).
fn build_article_nav(
    idx: usize,
    count: usize,
    id: &str,
    toc_entry_id: &str,
    include_toc: bool,
) -> String {
    let mut links = String::new();
    if idx > 0 {
        // Previous article's first page (article (idx+1)-1 == article-{idx}).
        links.push_str(&nav_anchor("nav-prev", &format!("#article-{idx}"), "\u{25C0} Prev"));
    }
    if include_toc {
        links.push_str(&nav_anchor("nav-toc", &format!("#{toc_entry_id}"), "\u{2261} Contents"));
    }
    links.push_str(&nav_anchor("nav-top", &format!("#{id}"), "\u{25B2} Top"));
    if idx + 1 < count {
        // Next article's first page (article (idx+1)+1 == article-{idx+2}).
        links.push_str(&nav_anchor("nav-next", &format!("#article-{}", idx + 2), "Next \u{25B6}"));
    }
    format!("<nav class=\"article-nav\">{links}</nav>")
}

fn build_bundle_html(
    articles: &[BundleArticle],
    cover_title: &str,
    cover_subtitle: &str,
    page_size: PageSize,
    include_toc: bool,
    include_article_nav: bool,
) -> String {
    // -------- Build Cover Page --------
    let today = chrono::Local::now().format("%B %e, %Y").to_string();
    let safe_cover_title = escape_html(cover_title).replace("&lt;br&gt;", "<br>");
    let safe_cover_subtitle = escape_html(cover_subtitle);

    let cover_html = format!(
        "<section class=\"cover-page\">
            <h1 class=\"cover-title\">{title}</h1>
            <h2 class=\"cover-subtitle\">{subtitle}</h2>
            <p class=\"cover-date\">{date}</p>
        </section>",
        title = safe_cover_title,
        subtitle = safe_cover_subtitle,
        date = today.trim()
    );

    // -------- Build TOC --------
    let toc_html = if include_toc {
        let mut toc_items = String::new();
        let mut last_section: Option<&str> = None;
        for (idx, article) in articles.iter().enumerate() {
            let article_id = format!("article-{}", idx + 1);
            let toc_entry_id = format!("toc-item-{}", idx + 1);
            let safe_title = escape_html(&article.title);
            let current_section = article.section.as_deref();

            if current_section != last_section {
                if let Some(section) = current_section {
                    let safe_section = escape_html(section);
                    toc_items.push_str(&format!(
                        "<li class=\"toc-section\">{}</li>\n",
                        safe_section
                    ));
                }
                last_section = current_section;
            }

            toc_items.push_str(&format!(
                "<li><a id=\"{toc_entry_id}\" href=\"#{article_id}\">{safe_title}</a></li>\n",
                toc_entry_id = toc_entry_id,
                article_id = article_id,
                safe_title = safe_title
            ));
        }

        format!(
            "<section class=\"toc-page\">
            <h1 class=\"toc-title\">Contents</h1>
            <ul class=\"toc-list\">
            {items}
            </ul>
        </section>",
            items = toc_items
        )
    } else {
        String::new()
    };

    // -------- Build Article Blocks --------
    let mut article_blocks = String::new();
    let article_count = articles.len();
    for (idx, article) in articles.iter().enumerate() {
        let id = format!("article-{}", idx + 1);
        let toc_entry_id = format!("toc-item-{}", idx + 1);
        let safe_title = escape_html(&article.title);

        let nav_html = if include_article_nav {
            build_article_nav(idx, article_count, &id, &toc_entry_id, include_toc)
        } else {
            String::new()
        };

        article_blocks.push_str(&format!(
            "<section id=\"{id}\" class=\"article-block\">
                <h1>{title}</h1>
                {body}
                {nav_html}
            </section>\n",
            id = id,
            title = safe_title,
            body = article.content_html,
            nav_html = nav_html
        ));
    }

    // -------- Combine HTML --------
    let toc_anchor = if include_toc {
        "<a id=\"toc\"></a>"
    } else {
        ""
    };
    format!(
        "<!DOCTYPE html>
<html>
<head>
<meta charset=\"utf-8\">
<title>rmfeeder – Multi Article</title>
<style>
{base_css}
{page_override_css}
</style>
</head>
<body>
{cover}
{toc_anchor}
{toc}
{articles}
</body>
</html>",
        base_css = BASE_CSS,
        page_override_css = page_size.page_override_css(),
        cover = cover_html,
        toc_anchor = toc_anchor,
        toc = toc_html,
        articles = article_blocks
    )
}

#[cfg(test)]
mod tests {
    use super::{BundleArticle, build_bundle_html};
    use crate::PageSize;

    fn art(title: &str) -> BundleArticle {
        BundleArticle {
            section: None,
            title: title.to_string(),
            content_html: format!("<p>{} body</p>", title),
        }
    }

    /// Three-article bundle, nav + TOC enabled: the standard render under test.
    fn three_article_html() -> String {
        let articles = vec![art("First"), art("Second"), art("Third")];
        build_bundle_html(&articles, "Bundle", "Subtitle", PageSize::Letter, true, true)
    }

    #[test]
    fn every_article_has_a_nav_block() {
        let html = three_article_html();
        assert_eq!(html.matches("class=\"article-nav\"").count(), 3);
    }

    #[test]
    fn contents_link_targets_own_toc_entry() {
        let html = three_article_html();
        assert!(html.contains("class=\"nav-link nav-toc\" href=\"#toc-item-1\""));
        assert!(html.contains("class=\"nav-link nav-toc\" href=\"#toc-item-2\""));
        assert!(html.contains("class=\"nav-link nav-toc\" href=\"#toc-item-3\""));
    }

    #[test]
    fn top_link_targets_own_article_on_every_article() {
        let html = three_article_html();
        assert!(html.contains("class=\"nav-link nav-top\" href=\"#article-1\""));
        assert!(html.contains("class=\"nav-link nav-top\" href=\"#article-2\""));
        assert!(html.contains("class=\"nav-link nav-top\" href=\"#article-3\""));
    }

    #[test]
    fn middle_article_has_prev_and_next() {
        let html = three_article_html();
        // The middle article (2) links back to 1 and forward to 3.
        assert!(html.contains("class=\"nav-link nav-prev\" href=\"#article-1\""));
        assert!(html.contains("class=\"nav-link nav-next\" href=\"#article-3\""));
    }

    #[test]
    fn first_article_has_no_prev() {
        let html = three_article_html();
        // No article links back to a nonexistent article-0.
        assert!(!html.contains("href=\"#article-0\""));
    }

    #[test]
    fn last_article_has_no_next() {
        let html = three_article_html();
        // No article links forward to a nonexistent article-4.
        assert!(!html.contains("href=\"#article-4\""));
    }

    #[test]
    fn single_article_bundle_has_toc_and_top_but_no_prev_next() {
        let html = build_bundle_html(
            &[art("Only")],
            "Bundle",
            "Subtitle",
            PageSize::Letter,
            true,
            true,
        );
        assert!(html.contains("class=\"nav-link nav-toc\" href=\"#toc-item-1\""));
        assert!(html.contains("class=\"nav-link nav-top\" href=\"#article-1\""));
        // Match the markup form, not the bare class name -- the embedded stylesheet
        // also mentions `.nav-prev` / `.nav-next` as selectors.
        assert!(!html.contains("class=\"nav-link nav-prev\""));
        assert!(!html.contains("class=\"nav-link nav-next\""));
    }

    #[test]
    fn contents_link_omitted_when_toc_disabled_but_nav_remains() {
        let html = build_bundle_html(
            &[art("A"), art("B")],
            "Bundle",
            "Subtitle",
            PageSize::Letter,
            false, // include_toc
            true,  // include_article_nav
        );
        assert!(!html.contains("nav-toc"));
        assert!(!html.contains("toc-item-1"));
        // prev/next/top navigation is still present without a TOC.
        assert!(html.contains("class=\"article-nav\""));
        assert!(html.contains("nav-top"));
        assert!(html.contains("class=\"nav-link nav-next\" href=\"#article-2\""));
    }

    #[test]
    fn nav_omitted_entirely_when_disabled() {
        let html = build_bundle_html(
            &[art("A"), art("B")],
            "Bundle",
            "Subtitle",
            PageSize::Letter,
            true,  // include_toc
            false, // include_article_nav
        );
        // Match the markup form, not the bare class name -- the embedded stylesheet
        // defines `.article-nav` / `.nav-link` selectors regardless of nav being emitted.
        assert!(!html.contains("class=\"article-nav\""));
        assert!(!html.contains("class=\"nav-link"));
    }

    #[test]
    fn old_back_to_toc_footer_is_gone() {
        let html = three_article_html();
        assert!(!html.contains("Back to TOC"));
        assert!(!html.contains("back-home"));
        assert!(!html.contains("📄"));
    }

    #[test]
    fn visible_nav_labels_present() {
        let html = three_article_html();
        assert!(html.contains("Prev"));
        assert!(html.contains("Contents"));
        assert!(html.contains("Top"));
        assert!(html.contains("Next"));
    }
}

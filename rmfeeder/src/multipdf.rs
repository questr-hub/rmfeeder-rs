use std::error::Error;
use std::fs::write;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::{PageSize, escape_html, extractor, fetcher, summarize_html, temp_html_path};
use reqwest::StatusCode;

const BASE_CSS: &str = include_str!("../styles.css");

/// Horizontal page margins from `styles.css`, in points (1.0in left + 0.5in right).
#[cfg(test)]
const PAGE_SIDE_MARGINS_PT: f64 = 108.0;

/// Measured single-row width of the widest four-link footer, in points. Below this the
/// row wraps to two lines and the margin box has to be taller to hold it. Derived from
/// rendered link rects (Prev 65pt + Contents 85pt + Top 60pt + Next 66pt, plus three
/// 6mm gaps), rounded down slightly -- rm2 sits just above it and does render one row.
const NAV_SINGLE_ROW_MIN_PT: f64 = 330.0;

/// Gap between the page's bottom edge and the bottom of the nav footer, in mm.
///
/// e-readers raise their own chrome over the bottom of the page. On reMarkable, following
/// an internal link pops a "jump back to where you came from" bar that covered the footer
/// up to the bottom of the arrow glyphs -- the nav was rendering only 3mm above the page
/// edge, well inside that bar. That bar reads as roughly 10-12mm tall, so 15mm clears it
/// with a little air.
///
/// One value for every target: the devices in use have comparable bottom chrome and a
/// single number is easier to reason about than a table of guesses. If the Kindle and
/// reMarkable ever need different clearances, this becomes a `TargetSpec` field alongside
/// `width_px`/`dpi` -- that is the natural home for a per-device fact.
///
/// This is a real distance on a rendered page, verified by reading footer link rects back
/// out of the PDF -- not a nominal CSS value.
const FOOTER_BOTTOM_CLEARANCE_MM: f64 = 15.0;

/// Rendered height of the footer row, in mm. Measured from PDF link rects: one row on
/// targets with a wide enough text column, two rows where it wraps (see
/// `NAV_SINGLE_ROW_MIN_PT`).
const NAV_ROW_HEIGHT_SINGLE_MM: f64 = 13.0;
const NAV_ROW_HEIGHT_WRAPPED_MM: f64 = 24.0;

/// The footer's own `padding-top` (0.5em), which sits between the top of the margin box
/// and the hairline rule. Counted so the margin adds up to the geometry we actually want.
const NAV_BOX_TOP_PAD_MM: f64 = 2.6;

/// Width of the page's text column for a target, in points.
fn content_width_pt(page_size: PageSize) -> f64 {
    let page_width_pt = (page_size.width_px() as f64 / page_size.dpi() as f64) * 72.0;
    page_width_pt - page_size.side_margins_pt()
}

/// Activates the running per-page navigation footer for a given target.
///
/// Injected into the bundle stylesheet ONLY when article nav is enabled, because
/// `styles.css` is shared with the single-article renderer (`pdf.rs`) and the enlarged
/// bottom margin below would silently shrink the text area of single-article PDFs that
/// have no footer to show.
///
/// `width: 100%` matters: a page margin box is shrink-to-fit by default, which would
/// collapse the row to its content width and defeat the flex auto-margins that pin Prev
/// to the left edge and Next to the right.
///
/// The bottom margin is derived, not tuned by hand. It has to hold three stacked things:
/// the footer's top padding, the footer row itself, and the device-UI clearance below it.
/// On narrow targets (a6 has only ~190pt of text column -- not enough for four links on
/// one line) the row wraps to two and the margin grows to match. Undersize this and
/// WeasyPrint silently clips links off the bottom of the page.
///
/// `vertical-align: top` is what makes the clearance useful: it pins the footer to the
/// top of the margin box so the spare height falls BELOW the nav, where the device chrome
/// is. Without it the box just grows around the footer and the clearance is absorbed
/// above, leaving the collision exactly as it was.
///
/// `@page` rules merge, so this overrides only margin-bottom -- the size override from
/// `PageSize::page_override_css` is unaffected.
fn nav_page_css(page_size: PageSize) -> String {
    let narrow = content_width_pt(page_size) < NAV_SINGLE_ROW_MIN_PT;
    // Two-row footer on narrow pages with base 12.5pt typography (like a6): tighter type
    // and padding keep the wrap at two lines, and the taller margin box holds both.
    // Paperwhite uses symmetric 9mm margins (~252pt column) + 10pt base type, so all four
    // compact links stay on a single row (~178pt wide) and only need the 30.6mm box.
    let compact = if narrow {
        "\n.article-nav { gap: 2mm; font-size: 0.9em; }\n.nav-link { min-height: 8mm; padding: 1.5mm 2mm; }"
    } else {
        ""
    };
    let row_height_mm = if narrow && page_size != PageSize::Paperwhite {
        NAV_ROW_HEIGHT_WRAPPED_MM
    } else {
        NAV_ROW_HEIGHT_SINGLE_MM
    };
    let margin_bottom_mm = NAV_BOX_TOP_PAD_MM + row_height_mm + FOOTER_BOTTOM_CLEARANCE_MM;
    format!(
        "@page {{
  margin-bottom: {margin_bottom_mm:.1}mm;
  @bottom-center {{ content: element(articlenav); width: 100%; vertical-align: top; }}
}}{compact}"
    )
}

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
        "This Week's Feeds",
        "Fresh from your subscriptions",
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
/// The returned element is emitted at the START of its article section and taken out of
/// flow by `position: running(articlenav)` (see styles.css), which is what makes it
/// repeat on every page of the article rather than appearing once at the end. Declaring
/// it at the start is load-bearing: a running element's value is set when it is
/// encountered in flow and carries forward to later pages, so the page where article N
/// begins must already have seen article N's nav -- otherwise that page would show
/// article N-1's links and send the reader to the wrong place.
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

        // Nav goes FIRST inside the section, not last: it is a running element, so its
        // position in flow decides which page starts showing it (see build_article_nav).
        article_blocks.push_str(&format!(
            "<section id=\"{id}\" class=\"article-block\">
                {nav_html}
                <h1>{title}</h1>
                {body}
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
    // Only bundles that actually render a footer pay for the enlarged bottom margin.
    let nav_page_css = if include_article_nav {
        nav_page_css(page_size)
    } else {
        String::new()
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
{nav_page_css}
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
        // Must follow BASE_CSS: it overrides the base @page margin-bottom.
        nav_page_css = nav_page_css,
        cover = cover_html,
        toc_anchor = toc_anchor,
        toc = toc_html,
        articles = article_blocks
    )
}

#[cfg(test)]
mod tests {
    use super::{
        BundleArticle, FOOTER_BOTTOM_CLEARANCE_MM, NAV_BOX_TOP_PAD_MM,
        NAV_ROW_HEIGHT_SINGLE_MM, NAV_ROW_HEIGHT_WRAPPED_MM, NAV_SINGLE_ROW_MIN_PT,
        build_bundle_html, content_width_pt,
    };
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

    // ---- Per-page footer: the nav must repeat on every page of its article, not just
    // the last one. That behaviour is produced by a running element painted into a page
    // margin box, so these tests pin the three things that make it work: the running
    // declaration, the margin box that consumes it, and the nav's position in flow.

    #[test]
    fn nav_is_declared_as_a_running_element() {
        let html = three_article_html();
        // Without this the nav renders in flow and appears once, at the article's end.
        assert!(html.contains("position: running(articlenav)"));
    }

    #[test]
    fn margin_box_pulls_the_running_nav_onto_every_page() {
        let html = three_article_html();
        assert!(html.contains("@bottom-center { content: element(articlenav); width: 100%;"));
    }

    #[test]
    fn nav_page_css_enlarges_bottom_margin_to_fit_the_footer() {
        let html = three_article_html();
        // The rendered row is ~37pt tall; the base 0.5in (36pt) margin would clip it.
        assert!(html.contains("margin-bottom: 30.6mm"));
    }

    #[test]
    fn enlarged_margin_is_declared_after_the_base_margin_so_it_wins() {
        let html = three_article_html();
        let base = html
            .find("margin-bottom: 0.5in")
            .expect("base stylesheet should still set a 0.5in bottom margin");
        let override_pos = html
            .find("margin-bottom: 30.6mm")
            .expect("nav page CSS should override the bottom margin");
        // Equal specificity: source order decides, so the override must come last.
        assert!(
            override_pos > base,
            "nav @page block must follow the base stylesheet"
        );
    }

    #[test]
    fn nav_precedes_the_body_in_every_article_section() {
        let html = three_article_html();
        let sections: Vec<&str> = html.split("<section id=\"article-").skip(1).collect();
        assert_eq!(sections.len(), 3);
        for (i, section) in sections.iter().enumerate() {
            let nav = section
                .find("class=\"article-nav\"")
                .unwrap_or_else(|| panic!("article {} has no nav", i + 1));
            let body = section
                .find("<h1>")
                .unwrap_or_else(|| panic!("article {} has no heading", i + 1));
            // A running element's value is set where it appears in flow. Declared after
            // the body, the page an article STARTS on would still carry the previous
            // article's nav -- sending the reader to the wrong article.
            assert!(
                nav < body,
                "article {} declares its nav after the body",
                i + 1
            );
        }
    }

    #[test]
    fn margin_box_css_absent_when_nav_disabled() {
        let html = build_bundle_html(
            &[art("A"), art("B")],
            "Bundle",
            "Subtitle",
            PageSize::Letter,
            true,  // include_toc
            false, // include_article_nav
        );
        // styles.css is shared with the single-article renderer, so a bundle with no
        // footer must not pay the enlarged bottom margin either.
        assert!(!html.contains("element(articlenav)"));
        assert!(!html.contains("margin-bottom: 30.6mm"));
    }

    #[test]
    fn page_size_override_survives_the_nav_page_block() {
        let html = build_bundle_html(
            &[art("A"), art("B")],
            "Bundle",
            "Subtitle",
            PageSize::Rm2,
            true,
            true,
        );
        // @page rules merge; the nav block sets only margin-bottom, so the target's
        // size override must still be present.
        assert!(html.contains(&PageSize::Rm2.page_override_css()));
        assert!(html.contains("element(articlenav)"));
    }

    // ---- Narrow targets. a6 has only ~190pt of text column, far too little for four
    // links on one line, so the footer wraps -- and a margin box sized for one row
    // silently clips the overflow, dropping links off the bottom of the page.

    #[test]
    fn narrow_target_gets_a_taller_margin_box() {
        let html = build_bundle_html(
            &[art("A"), art("B")],
            "Bundle",
            "Subtitle",
            PageSize::A6,
            true,
            true,
        );
        assert!(html.contains("margin-bottom: 41.6mm"));
        assert!(!html.contains("margin-bottom: 30.6mm"));
    }

    #[test]
    fn narrow_target_compacts_the_footer() {
        let html = build_bundle_html(
            &[art("A"), art("B")],
            "Bundle",
            "Subtitle",
            PageSize::A6,
            true,
            true,
        );
        assert!(html.contains("font-size: 0.9em"));
        assert!(html.contains("min-height: 8mm"));
    }

    #[test]
    fn wide_targets_keep_the_single_row_footer() {
        for size in [PageSize::Letter, PageSize::ScribeColorsoft, PageSize::Rm2] {
            let html =
                build_bundle_html(&[art("A"), art("B")], "Bundle", "Subtitle", size, true, true);
            assert!(
                html.contains("margin-bottom: 30.6mm"),
                "{size:?} should use the single-row footer"
            );
            assert!(!html.contains("margin-bottom: 41.6mm"), "{size:?}");
        }
    }

    // ---- Device UI safe area. e-readers raise their own chrome over the bottom of the
    // page; on reMarkable the "jump back" bar covered the footer. The margin box grows to
    // reserve clearance, and the footer is pinned to the top of that box so the clearance
    // lands below it.

    #[test]
    fn margin_box_pins_the_footer_to_its_top() {
        let html = three_article_html();
        // Without this the grown margin is absorbed above the nav and the device chrome
        // still covers it -- the render changes but the collision does not.
        assert!(html.contains("vertical-align: top"));
    }

    #[test]
    fn bottom_margin_is_the_sum_of_its_measured_parts() {
        // top padding + rendered row height + device clearance below.
        assert_eq!(
            NAV_BOX_TOP_PAD_MM + NAV_ROW_HEIGHT_SINGLE_MM + FOOTER_BOTTOM_CLEARANCE_MM,
            30.6
        );
        assert_eq!(
            NAV_BOX_TOP_PAD_MM + NAV_ROW_HEIGHT_WRAPPED_MM + FOOTER_BOTTOM_CLEARANCE_MM,
            41.6
        );
    }

    #[test]
    fn safe_area_applies_to_every_target() {
        // Sean chose a universal safe area, not a reMarkable-only one.
        for size in [
            PageSize::Letter,
            PageSize::Rm2,
            PageSize::Rpp,
            PageSize::ScribeColorsoft,
            PageSize::Scribe,
            PageSize::A6,
            PageSize::A5,
            PageSize::Ipad13,
        ] {
            let html =
                build_bundle_html(&[art("A"), art("B")], "Bundle", "Subtitle", size, true, true);
            let expected = if content_width_pt(size) < NAV_SINGLE_ROW_MIN_PT {
                "margin-bottom: 41.6mm"
            } else {
                "margin-bottom: 30.6mm"
            };
            assert!(html.contains(expected), "{size:?} missing {expected}");
            assert!(html.contains("vertical-align: top"), "{size:?}");
        }
    }

    #[test]
    fn side_margin_constant_still_matches_the_stylesheet() {
        // PAGE_SIDE_MARGINS_PT restates a fact owned by styles.css. If the stylesheet's
        // side margins change and this constant does not, content_width_pt goes quietly
        // wrong and narrow targets get a footer sized for the wrong column width.
        assert!(super::BASE_CSS.contains("margin-left: 1.0in;"));
        assert!(super::BASE_CSS.contains("margin-right: 0.5in;"));
        assert_eq!(super::PAGE_SIDE_MARGINS_PT, (1.0 + 0.5) * 72.0);
        assert_eq!(PageSize::Letter.side_margins_pt(), super::PAGE_SIDE_MARGINS_PT);
    }

    #[test]
    fn content_width_matches_known_target_geometry() {
        // 1.0in left + 0.5in right margins come out of the text column.
        assert_eq!(content_width_pt(PageSize::Letter).round(), 504.0);
        assert_eq!(content_width_pt(PageSize::A6).round(), 190.0);
        // rm2 sits just above the wrap threshold and does render one row.
        assert!(content_width_pt(PageSize::Rm2) > NAV_SINGLE_ROW_MIN_PT);
        assert!(content_width_pt(PageSize::A6) < NAV_SINGLE_ROW_MIN_PT);
    }

    #[test]
    fn paperwhite_uses_symmetric_margins_and_single_row_compact_footer() {
        assert_eq!(content_width_pt(PageSize::Paperwhite).round(), 252.0);
        let html = build_bundle_html(
            &[art("A"), art("B")],
            "Bundle",
            "Subtitle",
            PageSize::Paperwhite,
            true,
            true,
        );
        assert!(html.contains(&PageSize::Paperwhite.page_override_css()));
        assert!(html.contains("margin-bottom: 30.6mm"));
        assert!(!html.contains("margin-bottom: 41.6mm"));
        assert!(html.contains("font-size: 0.9em"));
        assert!(html.contains("min-height: 8mm"));
        assert!(html.contains("vertical-align: top"));
    }

    #[test]
    fn exactly_one_nav_element_per_article() {
        let html = three_article_html();
        // A second copy would mean the element was left in flow as well as running.
        assert_eq!(html.matches("<nav class=\"article-nav\">").count(), 3);
    }
}

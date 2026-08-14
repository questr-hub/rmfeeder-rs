# Better Article Navigation

## Goal

Replace the single end-of-article "Back to TOC" link with a compact navigation
footer that lets a reader move around a multi-article bundle directly from the page
they are reading. From any article footer the reader can:

1. **Contents** -- jump back to the TOC entry this article is linked from
2. **Prev** -- jump to the first page of the previous article
3. **Next** -- jump to the first page of the next article
4. **Top** -- jump to the beginning of the current article

This supersedes and removes the existing single "Back to TOC" link.

## Core User Journey

While reading an article in a bundle PDF on the Scribe Colorsoft, the reader sees a
single row of tappable links at the bottom of **whatever page they are on**. One tap
takes them to the contents page, to the next or previous article, or back to the top of
what they are reading -- without pinch-zooming the TOC, paging by hand, or first paging
to the end of the article they are in.

## Context and Constraints

This is a static PDF rendered by **WeasyPrint** from concatenated HTML, read on an
e-ink device. That shapes every decision:

- **No JavaScript, no hover, no animation.** Navigation must be plain anchor links.
- **Internal links work.** `href="#anchor"` becomes a real PDF GoTo link. The current
  "Back to TOC" link already relies on this, so tap-to-navigate is proven on device.
- **E-ink, slow refresh.** Every tap costs a full-page refresh, so a dead/disabled
  link is a real cost, not a cosmetic one.
- **Touch + stylus input.** Tap targets must be finger-sized and well separated.

### Target devices: color-default, mono-safe

rmfeeder renders to a chosen `page_size` target. The owner's personal default, set in
`~/.config/rmfeeder/rmfeeder.toml` as `page_size = "scribe-colorsoft"`, is the **Kindle
Scribe Colorsoft -- a color e-ink device (1980x2640, 300 DPI)**. A monochrome
**reMarkable 2** (`rm2`, 1404x1872, 226 DPI) is still in use, mainly for development
testing of rmfeeder and other apps.

Design principle: **color as progressive enhancement, never as the sole signal.**

- Color *may* be used to make the footer warmer or to tint the directional glyphs on
  the Colorsoft -- this is a genuine improvement on a color panel, not noise.
- But every link must remain fully legible and distinguishable on monochrome `rm2`:
  meaning is carried by **shape, label, position, and underline**, with color layered
  on top. A reader on `rm2` must lose nothing by losing the color.
- Keep contrast high regardless: e-ink color is muted and low-saturation, so a faint
  pastel tint reads as gray. Prefer near-black ink plus, at most, one saturated accent.

### Current state

In `rmfeeder/src/multipdf.rs`, the article build loop appends one footer per article:

```
<p><a class="back-home" href="#toc-item-{N}">[doc] Back to TOC</a></p>
```

gated by `include_back_to_toc_links && include_toc`. Anchors already in the document:

| Anchor | What it is |
|---|---|
| `#toc` | the TOC page |
| `#toc-item-{N}` | the TOC list entry for article N |
| `#article-{N}` | article N's section (its first page) |

Because `.article-block { page-break-before: always }` (in `rmfeeder/styles.css`),
**`#article-{N}` is already the first page of article N.** No new first-page anchors are
needed -- Prev is `#article-{N-1}`, Next is `#article-{N+1}`, Top is `#article-{N}`.

## Target Model

For article N (1-based, `idx + 1` in the loop):

| Link | Target | Shown when |
|---|---|---|
| Contents | `#toc-item-{N}` | bundle has a TOC (`include_toc`) |
| Prev | `#article-{N-1}` | not the first article (`idx > 0`) |
| Top | `#article-{N}` | article spans more than one page |
| Next | `#article-{N+1}` | not the last article (`idx + 1 < len`) |

## UX Design

### Layout

Single full-width row, four cells, directional metaphor preserved:

```
+---------------------------------------------------------------+
|  <- Prev          Contents        Top              Next ->     |
+---------------------------------------------------------------+
```

- A single hairline rule (1px, ~60% gray) **above** the row detaches it from body text.
- **Prev** anchors hard-left, **Next** hard-right (universal directional convention).
  The two current-article actions (Contents, Top) sit toward the center.
- No vertical-bar `|` separators -- a bar reads as tappable and competes with the slow
  refresh. Separate cells with whitespace only.
- Do not use a 2x2 grid: four quadrants on a narrow page read as a form and increase
  mis-taps. One row, `flex-wrap` enabled as a safety net for narrow page sizes (A6/RM).

### Labeling

The CUJ called the previous-article link "Last." **Reject "Last"** -- it is ambiguous
with "the last (final) article in the bundle." Use short, equal-length, symmetric words:

| Action | Label | Why |
|---|---|---|
| previous article | **Prev** | symmetric with Next, scans fast on a narrow page |
| TOC entry | **Contents** | shorter than "Back to TOC", no jargon |
| current article top | **Top** | "Article Top" only if width allows |
| next article | **Next** | symmetric with Prev |

### Glyphs

Solid geometric shapes render crisp on e-ink and have no color-emoji form, so they
render predictably and can be tinted deliberately via CSS rather than picking up an
unwanted emoji palette. Glyph sits **left** of the label:

| Link | Glyph | Codepoint | Fallback |
|---|---|---|---|
| Prev | left triangle | U+25C0 | U+2190 |
| Next | right triangle | U+25B6 | U+2192 |
| Top | up triangle | U+25B2 | U+2191 |
| Contents | three bars | U+2261 | word alone |

**Embed a known font** (DejaVu Sans or Noto Sans) in the WeasyPrint stylesheet so glyph
coverage is guaranteed -- do not trust the reader's font fallback. Avoid color *emoji*
(the current "[doc]" page emoji is exactly what to remove), but a deliberate CSS tint on
these monochrome shapes is fine and is where color enhancement belongs (see below).

**Optional color accent (Colorsoft).** The directional triangles may take one saturated
accent color -- for example Prev/Next in a single ink (a deep blue or terracotta that
stays dark on muted e-ink color), Contents/Top left near-black. This must be additive:
on `rm2` the same glyphs render dark gray and the footer still reads correctly. Do not
encode any meaning in hue alone (e.g. never "red = disabled"); edge cases omit links
rather than recolor them.

### Tap targets

Specify tap targets in physical units (mm) so they hold across targets -- the Colorsoft
default is 300 DPI and `rm2` is 226 DPI, but `padding`/`min-height` in mm render the same
physical size on both. Aim for a physical hit area of ~10mm:

- Each link is `display: inline-block` filling its cell so the **whole cell** is tappable,
  not just the glyph: `min-height: 10mm; padding: 3mm 4mm`.
- Enforce a real gap between cells (minimum ~6mm) so a fingertip cannot bridge two links.

### Edge cases -- omit, never disable

A greyed/disabled link in a static PDF still looks tappable; a dead tap costs a full
e-ink refresh and erodes trust. **Absence is honest**, and the row re-balances cleanly.

| Situation | Footer |
|---|---|
| First article | drop **Prev**; re-center the remaining links |
| Last article | drop **Next**; re-center |
| Single-page article | drop **Top** (reader is already at the top) |
| No TOC (single-article bundle, `--markdown` etc.) | drop **Contents** |
| Single-page **and** single-article | footer has nothing useful -- omit it entirely |

### Placement: end-of-article vs per-page

**v1 decision (superseded): end-of-article footer only.** A per-page running footer was
rejected for v1 on two technical objections and one UX one:

- WeasyPrint cannot map distinct running elements to distinct named pages without
  `@page :nth(...)`, which it does not support -- so a per-article *changing* running
  footer is not cleanly achievable.
- Link clickability **inside** running/margin-box content is historically unreliable in
  WeasyPrint and is unverified here.
- A footer on every page clutters a slow-refresh e-ink display; e-ink reading is mostly
  linear and mid-article jumps are rare.

**v2 decision: per-page running footer.** Both technical objections were tested against
WeasyPrint 69.0 and neither holds. The UX objection was overruled by the reader: paging
to the end of a long article just to reach a navigation link is the exact cost the
footer exists to remove.

What the spike found:

- **Named pages are not needed.** A single running element name is enough. Each article
  declares its own `.article-nav` with `position: running(articlenav)`; the running
  *value* is replaced each time a new one is encountered in flow, so every page shows
  the nav of whichever article it belongs to. No `@page :nth()` required.
- **Links in margin boxes are real links.** Anchors inside the `@bottom-center` box emit
  genuine `/Subtype /Link` GoTo annotations with correct `/Dest` values, one set per
  page. Verified by reading annotations back out of rendered PDFs.

The load-bearing detail: the nav element must be emitted at the **start** of its article
section, not the end. A running element's value is set where it appears in flow, so a
nav declared after the body would leave the page an article *starts* on still carrying
the previous article's links -- silently sending the reader to the wrong article.

### Fitting the footer into the page margin

The footer lives in the page's bottom margin, so the margin must be sized to hold it or
the margin box clips the overflow. The margin is derived from three measured parts
stacked vertically, not hand-tuned:

```
margin-bottom = footer top padding + rendered row height + device UI clearance
```

- Row height: 13mm for a single row. Narrow targets wrap to two rows at 24mm -- `a6`
  has only ~190pt of text column and `a5` ~312pt, not enough for four links on one
  line. Below a ~330pt column the footer is also compacted (smaller type, tighter
  padding and gaps), with tap targets staying at least 8mm tall.
- Device UI clearance: see below.

### Device UI clearance

e-readers raise their own chrome over the bottom of the page. On reMarkable, following
an internal link pops a "jump back to where you came from" bar that covered the footer
up to the bottom of the arrow glyphs -- the footer was rendering only 3mm above the page
edge, well inside that bar.

`FOOTER_BOTTOM_CLEARANCE_MM` reserves **15mm** between the page's bottom edge and the
bottom of the footer. The reMarkable bar reads as roughly 10-12mm tall, so 15mm clears
it with a little air. Applied to every target, not just reMarkable, since the devices in
use have comparable bottom chrome. If the Kindle and reMarkable ever need different
values this becomes a `TargetSpec` field alongside `width_px`/`dpi`, which is the natural
home for a per-device fact.

`vertical-align: top` on the margin box is what makes the clearance work. It pins the
footer to the top of the box so the spare height falls **below** the nav, where the
chrome is. Without it the box simply grows around the footer, the clearance is absorbed
above, and the collision is unchanged -- the render looks different but nothing is fixed.

The clearance is verified as a real distance on rendered pages by reading footer link
rects back out of the PDF, not by trusting the nominal CSS value.

This CSS is injected from `multipdf.rs` only when article nav is enabled, because
`styles.css` is shared with the single-article renderer (`pdf.rs`), which has no footer
and must not lose text area to a margin it does not need.

## Additional Navigation Ideas (PM expansion, prioritized)

Beyond the requested four, these exploit data the pipeline already has (sections from
`categorize.rs`, article counts, word counts). Recommend shipping the core footer first,
then this tier roughly in priority order:

| Idea | Description | Feasible in static WeasyPrint? |
|---|---|---|
| **Skip to next section** | footer/section-break link past the rest of the current theme to the next section's first article | Yes -- compute next-section first index. High value for themed bundles |
| **Section breadcrumb** | article header shows "Technology > <title>" so the reader knows the current theme | Yes -- section already on the article |
| **Start reading** | a link at the bottom of the TOC jumping to article 1 (`#article-1`) | Yes, trivial, one-tap entry |
| **Reading-time hint** | "~6 min" beside each TOC entry and in the article header, from word count | Yes -- count at build time |
| **Position badge** | "3 / 18" in the article header (article N of total) | Yes -- trivial static string |
| **Next in this theme** | footer link to the next article within the same section | Yes -- compute next same-section index |
| **Progress ribbon** | thin filled bar in the footer, width proportional to article index | Yes -- static per-article width |
| **Home / cover** | a "Cover" link; requires adding `id="cover"` to the cover section | Yes -- add one anchor |

Recommended first follow-ups: **Skip to next section** and **Section breadcrumb** (both
reuse existing section data and meaningfully help skimming a categorized bundle), then
**Start reading** and **Reading-time**.

## Recommended Approach (decision summary)

1. Ship the **4-link end-of-article footer**: Prev / Contents / Top / Next, with omit-not-
   disable edge handling and conditional Top.
2. Use **solid-triangle glyphs + embedded font**, single row, generous tap targets.
3. **Defer** the per-page running footer to a prototype spike (clickability gate).
4. Treat section-aware navigation (Skip-to-section, breadcrumb) as the next increment.

## Implementation Guidance

Target file: `rmfeeder/src/multipdf.rs` (build loop ~lines 238-264, tests ~299-352) and
`rmfeeder/styles.css` (`.back-home` block near line 261).

### Build loop

Inside `for (idx, article) in articles.iter().enumerate()`, after the existing `id` and
`toc_entry_id`, derive neighbor targets from `idx` and `articles.len()`:

- `let n = idx + 1;` (1-based, matches existing ids)
- prev exists when `idx > 0` -> `format!("article-{}", idx)` (this is N-1)
- next exists when `idx + 1 < articles.len()` -> `format!("article-{}", idx + 2)` (N+1)
- top target is the article's own id, `#article-{n}`

Replace `back_to_toc_html` with a single `nav_html` string built by pushing each `<a>`
only when its condition holds, wrapped in one container:

```html
<nav class="article-nav">
  <a class="nav-link nav-prev" href="#article-{n-1}">...Prev</a>   <!-- if prev -->
  <a class="nav-link nav-toc"  href="#toc-item-{n}">...Contents</a> <!-- if include_toc -->
  <a class="nav-link nav-top"  href="#article-{n}">...Top</a>       <!-- if multi-page -->
  <a class="nav-link nav-next" href="#article-{n+1}">...Next</a>   <!-- if next -->
</nav>
```

Substitute `nav_html` at the `{back_to_toc_html}` slot (multipdf.rs:257).

Note on "multi-page" gating for **Top**: WeasyPrint does the pagination, so the Rust side
cannot cheaply know an article's page count at HTML-build time. Two pragmatic options --
(a) always include Top (simplest; harmless on a 1-page article, just slightly redundant),
or (b) approximate with a content-length heuristic (e.g. include Top only when rendered
text exceeds ~N characters). **Recommend (a) for v1**; revisit if redundancy annoys.

### Gating flag

Rename `include_back_to_toc_links` -> `include_article_nav` and update the signature and
both call sites. The flag now gates the whole `<nav>`; the **Contents** link inside stays
sub-gated by `include_toc` so a TOC-disabled bundle still gets Prev/Next/Top. Avoid a
config struct for now -- one boolean plus `include_toc` is sufficient.

### CSS

Replace the `.back-home` block in `styles.css` (~line 261). Starting points (tune on
device). Default ink is near-black so the footer is correct on monochrome `rm2`; the
optional `.nav-prev/.nav-next` accent below is the only color, and it degrades to dark
on a mono panel:

```css
.article-nav {
  display: flex;
  flex-wrap: wrap;
  gap: 6mm;
  margin-top: 1.5em;
  padding-top: 0.6em;
  border-top: 1px solid #999;
  font-size: 1.05em;
}
.nav-link {
  display: inline-block;
  min-height: 10mm;
  padding: 3mm 4mm;
  text-decoration-line: underline;
  text-decoration-style: dotted;
  text-decoration-color: #666;
  text-underline-offset: 0.12em;
  font-weight: 500;
}
.nav-prev { margin-right: auto; }  /* hard-left */
.nav-next { margin-left: auto; }   /* hard-right */

/* Optional Colorsoft accent -- additive only; reads dark on mono rm2.
   Meaning still carried by glyph + label + position, never hue. */
.nav-prev, .nav-next { color: #1f4e79; }  /* deep blue stays dark on muted e-ink color */
```

Embed the glyph font alongside (e.g. `@font-face` for DejaVu Sans) so the triangles
render regardless of reader fallback.

Because color is a per-device enhancement, the accent could later be gated on the
active target (apply only for `scribe-colorsoft` / other color panels, omit for `rm2`).
For v1 a single dark accent that reads correctly on both is simpler and sufficient.

### Tests

`multipdf.rs` tests at ~299-352 assert the exact old strings and will break:

- `back_to_toc_links_target_their_own_toc_entry` -- asserts `href="#toc-item-1">[doc] Back
  to TOC</a>`; the label and markup change, so update it.
- `back_to_toc_links_are_omitted_when_toc_is_disabled` -- update for the renamed flag;
  assert specifically on absence of `toc-item-1` (the Contents link), not the whole nav,
  since Prev/Next/Top can still appear.

Add a **3-article fixture** (so the middle article has both neighbors) and assert:

- every article: nav present, `nav-toc` with `href="#toc-item-{n}"`, `nav-top` with
  `href="#article-{n}"`
- middle article: `nav-prev` -> `href="#article-1"` and `nav-next` -> `href="#article-3"`
- first article: nav present, NO `nav-prev` / no `href="#article-0"`
- last article: nav present, NO `nav-next`
- single-article bundle: `nav-toc` + `nav-top` present, NO `nav-prev`, NO `nav-next`
- `include_article_nav = false`: `!html.contains("article-nav")`

## Acceptance Checklist

- [ ] Each article footer shows Prev / Contents / Top / Next as applicable
- [ ] Old single "Back to TOC" link and its page emoji are gone
- [ ] Prev -> previous article first page; Next -> next article first page (verified on device)
- [ ] Contents -> the article's own TOC entry; Top -> the article's first page
- [ ] First article omits Prev; last article omits Next; single-article omits Contents
- [ ] Links are finger-sized (~10mm) with >=6mm separation; no mis-taps on device
- [ ] Glyphs render solid black (embedded font), no color
- [ ] Updated and new `multipdf.rs` tests pass
- [ ] Footer appears at the bottom of **every** page of an article, not just the last
- [ ] Each page's footer targets its own article, across article boundaries
- [ ] Cover and TOC pages carry no footer
- [ ] Footer is not clipped on the narrowest target (`a6`)
- [ ] Footer sits 15mm above the page bottom edge, clear of the reMarkable UI bar

## Resolved: per-page footer spike

The spike ran against WeasyPrint 69.0 and passed, so the per-page footer shipped.

What was verified in the generated PDFs (by reading link annotations back out, not by
eyeballing the rendering):

- Anchors inside the `@bottom-center` margin box become real `/Subtype /Link` GoTo
  annotations with correct `/Dest` values.
- The footer repeats on every page of its article, including continuation pages that
  contain no markup of their own.
- Each page carries the nav of its *own* article -- the article-boundary handoff picks
  up the new article's nav on the page that article begins on.
- Cover and TOC pages carry no footer, because no running element has been encountered
  in flow yet at that point in the document.
- Prev is omitted on the first article and Next on the last, so no link is ever dead.

One residual quirk, pre-existing and harmless: WeasyPrint emits a second, zero-width
link annotation alongside each real one. It has no tappable area. It appears on TOC
links too, so it is not specific to the footer.

**Still to confirm on device:** that the Kindle Scribe Colorsoft reader honors a GoTo
annotation painted in the page margin. The annotations are structurally identical to the
TOC links that already work there, so this is expected to pass, but it is a reader
behavior and cannot be proven from the PDF alone. Render the sample with
`scripts/render-nav-sample.sh` and tap-test.

## Assumptions to Verify

- The PDF reader on the **default device (Kindle Scribe Colorsoft)** honors internal
  GoTo links on tap. The existing Back-to-TOC link proves this on `rm2`; confirm it on
  the Kindle reader, which is the primary reading target now.
- WeasyPrint embeds and renders the chosen glyph font; confirm triangles render crisp in
  a generated PDF before finalizing CSS.
- The optional accent color renders with acceptable contrast on the Colorsoft's muted
  color e-ink, and the same footer stays fully legible on monochrome `rm2`. Verify by
  rendering one bundle at `--page-size scribe-colorsoft` and one at `--page-size rm2`.

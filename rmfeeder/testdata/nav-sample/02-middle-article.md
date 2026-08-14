# The Middle Article

This is the second article. As a middle article it should show the full footer:
**Prev**, **Contents**, **Top**, and **Next**.

Tapping **Prev** should take you to the first page of "Getting Started". Tapping
**Next** should take you to the first page of the third article. Tapping **Contents**
should return you to this article's entry in the table of contents.

This article is deliberately long. It has to span several pages, because the footer's
whole purpose is to be reachable from **every** page of an article -- not just the last
one. Each section below is marked so you can tell, while tap-testing on device, which
page you were on when you tapped.

> A blockquote, to exercise a little markdown rendering.

## Section 1 -- still on the opening page

On this page the footer should already be visible at the bottom. Note that **Top**
points at the page you are on, so tapping it here is a no-op. That is expected: with a
single footer per article, Top cannot know which page it is being painted on.

Filler follows so the article keeps flowing onto later pages. The point of the filler is
purely mechanical -- it pushes the text past a page boundary so there is a genuine
continuation page to check.

Reading on e-ink is a paging experience, not a scrolling one. Every tap costs a full
refresh, so the cost of having to page forward through a long article just to reach a
navigation link is real. That cost is what this change removes.

## Section 2 -- you should be on a continuation page now

If the footer is visible at the bottom of this page, the feature works. Before this
change the footer only existed once, in the flow of the document, at the very end of the
article -- so this page would have had nothing at the bottom at all.

Tap **Contents** from here. It should land on this article's entry in the table of
contents, not the first article's and not the third's. Getting that wrong is the most
damaging possible failure of a running footer, because the reader is silently sent to
the wrong place and has no way to tell it was wrong.

The mechanism is a CSS running element. The footer is declared once per article, taken
out of the normal flow, and painted into the page's bottom margin box on every page the
article covers.

## Section 3 -- deeper into the article

Because the running element's value is set at the point where it appears in the document
flow, the footer is emitted at the **start** of each article rather than the end. If it
were declared at the end, the page an article starts on would still be carrying the
previous article's footer.

Tap **Prev** from this page. It should take you to the first page of "Getting Started" --
the beginning of the previous article, not wherever you happened to be in it.

More filler, to be certain of crossing another page boundary. The precise page count does
not matter; what matters is that there is more than one page and that every one of them
carries the footer.

## Section 4 -- near the end

Tap **Next** from here. It should take you to the first page of the third article.

The footer sits inside the page's bottom margin, which is enlarged for bundles to make
room for it. Single-article PDFs do not get a footer, so they do not pay for the extra
margin either.

## Section 5 -- the last page of this article

This is the end of the middle article. The footer here should look exactly like the
footer on every preceding page of this article -- same four links, same targets. The
last page is no longer special.

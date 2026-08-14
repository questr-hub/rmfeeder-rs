#!/usr/bin/env bash
#
# render-feed-titles-sample.sh -- build the feed-attribution sample bundle so you can
# check on a device that every article says which feed it came from.
#
# Renders the same 3-feed bundle once per target (default: scribe-colorsoft and rm2,
# the two devices in rotation). Pass targets as arguments to override:
#
#   ./scripts/render-feed-titles-sample.sh              # scribe-colorsoft + rm2
#   ./scripts/render-feed-titles-sample.sh rm2          # just rm2
#   ./scripts/render-feed-titles-sample.sh a6 letter    # any --list-targets value
#
# What to check on device:
#   - every TOC entry ends in "(Feed Name)"
#   - every article page shows a "Feed:" line above its "Source:" line
#   - both appear WITHOUT --summarize; the source line is no longer gated behind it
#   - the third feed's outline has NO title/text attribute on purpose, so its name
#     ("The Intercept") can only have come from the feed document itself -- that is
#     the second lookup tier proving itself
#   - the section headings ("SECURITY & PRIVACY") are OPML folders, a separate axis
#     from the feed name, and the ampersand must render as a single "&"
#
# NOTE: this hits the live network. The feeds below are real, so a sample depends on
# them being up and having recent items. It is a sample renderer, not a unit test --
# `cargo test` covers the logic offline.
#
# STATE ISOLATION: rmfeeder has no --state-db flag; the seen-item DB comes only from
# the config file. This script writes a throwaway config pointing at a temp DB and
# deletes it each run, so it (a) never marks anything in your real state DB at
# ~/.local/share/rmfeeder/, which would make those articles vanish from your next
# genuine --feeds run, and (b) produces the same bundle every time instead of an
# empty one on the second invocation.
#
# Output PDFs land in test-output/.
#
set -euo pipefail

# Resolve repo root from this script's location (scripts/ -> repo root).
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${REPO_ROOT}/test-output"
MANIFEST="${REPO_ROOT}/rmfeeder/Cargo.toml"

TARGETS=("$@")
if [ ${#TARGETS[@]} -eq 0 ]; then
  TARGETS=(scribe-colorsoft rm2)
fi

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${WORK_DIR}"' EXIT

mkdir -p "${OUT_DIR}"

# The fixture lives here rather than in testdata/ because the repo gitignores *.opml
# to keep personal feed lists out of version control. Each feed is chosen to exercise
# one tier of the feed-name lookup.
cat > "${WORK_DIR}/feeds.opml" <<'OPML'
<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
<head><title>feed-titles sample</title></head>
<body>
<outline text="Security &amp; Privacy" title="Security &amp; Privacy">
  <!-- Tier 1: a clean OPML title, which wins over whatever the feed calls itself. -->
  <outline title="Krebs on Security" text="Krebs on Security" type="rss"
           xmlUrl="http://krebsonsecurity.com/feed/" htmlUrl="https://krebsonsecurity.com" />
  <!-- Tier 1 again, but an ugly curated name. It is passed through verbatim,
       because it is what you would see in your reader. Shorten it in your own
       feeds.opml if it wraps awkwardly on the narrower targets. -->
  <outline title="www.theregister.com - Articles" text="www.theregister.com - Articles"
           type="rss" xmlUrl="http://www.theregister.co.uk/security/headlines.atom" />
</outline>
<outline text="NoTitleFolder" title="NoTitleFolder">
  <!-- Tier 2: deliberately no title/text attribute, so the name must come from the
       feed document's own <title>. If this renders as a bare domain instead, the
       feed-document tier has regressed. -->
  <outline type="rss" xmlUrl="https://theintercept.com/feed" />
</outline>
</body>
</opml>
OPML

cat > "${WORK_DIR}/rmfeeder.toml" <<EOF
state_db_path = "${WORK_DIR}/state.sqlite"
feeds_opml_path = "${WORK_DIR}/feeds.opml"
EOF

render() {
  local target="$1"
  local out="${OUT_DIR}/feed-titles-sample-${target}.pdf"
  echo "==> Rendering ${target} -> ${out}"
  # Fresh state per target, or the second render finds every article already seen
  # and exits with "no items were included in output".
  rm -f "${WORK_DIR}/state.sqlite"
  cargo run --manifest-path "${MANIFEST}" --bin rmfeeder --quiet -- \
    --config "${WORK_DIR}/rmfeeder.toml" \
    --feeds \
    --limit 1 \
    --no-categories \
    --page-size "${target}" \
    --output "${out}"
}

for target in "${TARGETS[@]}"; do
  render "${target}"
done

echo
echo "Done. Open these and confirm each article names its feed:"
for target in "${TARGETS[@]}"; do
  echo "  ${OUT_DIR}/feed-titles-sample-${target}.pdf"
done

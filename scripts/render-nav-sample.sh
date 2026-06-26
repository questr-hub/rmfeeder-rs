#!/usr/bin/env bash
#
# render-nav-sample.sh -- build the article-navigation sample bundle so you can
# tap-test the footer links on a device.
#
# It renders the 3-article sample (rmfeeder/testdata/nav-sample) twice:
#   - scribe-colorsoft  (color, the personal default target)
#   - rm2               (monochrome, to confirm the footer stays mono-safe)
#
# Output PDFs land in test-output/. Open them in your PDF reader and tap:
#   Prev / Contents / Top / Next  in each article footer.
#
# Usage:  ./scripts/render-nav-sample.sh
#
set -euo pipefail

# Resolve repo root from this script's location (scripts/ -> repo root).
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SAMPLE_DIR="${REPO_ROOT}/rmfeeder/testdata/nav-sample"
OUT_DIR="${REPO_ROOT}/test-output"
MANIFEST="${REPO_ROOT}/rmfeeder/Cargo.toml"

mkdir -p "${OUT_DIR}"

render() {
  local target="$1"
  local out="${OUT_DIR}/nav-sample-${target}.pdf"
  echo "==> Rendering ${target} -> ${out}"
  cargo run --manifest-path "${MANIFEST}" --bin rmfeeder --quiet -- \
    --markdown-dir "${SAMPLE_DIR}" \
    --page-size "${target}" \
    --output "${out}"
}

render scribe-colorsoft
render rm2

echo
echo "Done. Tap-test these in a PDF reader:"
echo "  ${OUT_DIR}/nav-sample-scribe-colorsoft.pdf"
echo "  ${OUT_DIR}/nav-sample-rm2.pdf"

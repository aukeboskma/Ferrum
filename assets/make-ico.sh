#!/usr/bin/env bash
# Makes icon.ico (the Windows client) from icon.svg. Needs Playwright and ImageMagick.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
node - "$TMP" <<'JS'
const { chromium } = require('playwright'), fs = require('fs');
(async () => {
  const svg = 'data:image/svg+xml;base64,' + fs.readFileSync('icon.svg').toString('base64');
  const b = await chromium.launch(), p = await b.newPage();
  for (const s of [16, 20, 24, 32, 40, 48, 64, 128, 256]) {
    await p.setViewportSize({ width: s, height: s });
    await p.setContent(`<style>body { margin:0 } img { display:block }</style><img width=${s} height=${s} src="${svg}">`);
    await p.screenshot({ path: `${process.argv[2]}/${String(s).padStart(3, 0)}.png`, omitBackground: true });
  }
  await b.close();
})();
JS
convert "$TMP"/*.png icon.ico

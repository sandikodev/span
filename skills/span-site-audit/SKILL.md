---
name: span-site-audit
description: Deep static/reversing, dynamic multi-viewport browser, and agentic SEO audit workflow for sandikodev.github.io/span/ (Astro 5 + Starlight site branch + synced main/docs). Use before merging UI, CSS, font, asset, sitemap, or SEO updates to Span's documentation website.
---

# Span Site Audit & Reversing Protocol

Use this skill whenever editing Span's website (`site` branch), `docs/guides/*`, `assets/*`, or `.github/workflows/pages.yml`.

## 1. Sync Invariant (`main` -> `site`)
- Always check both `main` (`docs/`, `README.md`, `CHANGELOG.md`, `runtimes.json`, `assets/`) and `site` (`astro.config.mjs`, `scripts/sync-docs.mjs`, `scripts/audit-site.mjs`, `src/`).
- Never commit manual resized images only in `site/public/brand/` — asset derivatives (`favicon-48.png`, `apple-touch-icon.png`, `icon-192/512.png`, compressed `social-preview.png`) must be produced by `scripts/sync-docs.mjs` via `sharp`.
- Always check product truth against `src/app.rs` and `src/supervisor/stack.rs` before writing UI copy or previews (Span supervises `Supergateway` + `Cloudflare Tunnel` directly — zero custom OAuth proxy or passcode).

## 2. Mandatory Build & Static Reversing Gate (`site`)
```bash
bun run sync -- --source /path/to/span --target .
bun run check
SKIP_SYNC=1 bun run build
bun run audit
```
`bun run audit` (`scripts/audit-site.mjs`) must pass with 0 errors:
- Zero render-blocking `<link rel="stylesheet">` (except `media="print"`).
- Zero base64 `data:font/` blobs inside inlined CSS (`assetsInlineLimit` trap).
- `<= 4–6` Latin-only `@font-face` rules; externalized `dist/_astro/ui.*.css`.
- Exactly 1 `<h1>` per page; `canonical` ends with `/`; `404.html` has `noindex`.
- All `<img>` tags have explicit `width` + `height`.
- Valid JSON-LD (`SoftwareApplication` on `/` & `/releases/`, `WebSite` on `/`, `BreadcrumbList` on subpages).
- Valid `robots.txt`, `sitemap-index.xml`, `sitemap-0.xml`, `sitemap.xml` (with `<lastmod>`, excluding `/404/`), `llms.txt`, `llms-full.txt`, and `manifest.webmanifest`.
- Zero broken internal `/span/...` href/src targets across all routes.

## 3. Dynamic Multi-Viewport & Interactive Browser Checks
Run headless browser verification (Playwright / Obscura) across `1440×900` Desktop, `768×1024` Tablet (Starlight's `50rem` drawer boundary), and `390×844` Mobile in Light and Dark themes:
- Zero horizontal overflow (`scrollWidth <= innerWidth`) across all routes including `/releases/` mobile stacked cards.
- Header `ThemeSelect` remains visible & `>= 44px` tall on splash pages (`/span/`, `/404/`) below `800px`.
- Interactive tabs (`MultiDeviceDiagram`, `SpanControlSurface`) keep `0px` height jump across switches (`CLS === 0`).
- `Ctrl+K` / Search button awaits lazy Pagefind load (`ui.css` + `ui-core.js`), focuses `<input>`, and returns results cleanly.

## 4. Deployed Production & GSC Verification
- Verify `https://sandikodev.github.io/span/sitemap-index.xml` and `/span/sitemap.xml` return HTTP 200 XML (in Google Search Console, submit the XML sitemap URL, never `/span/`).
- Check origin root `https://sandikodev.github.io/robots.txt` alongside `/span/llms.txt` and PSI/CrUX/Lighthouse scores (`Performance`, `Accessibility`, `Best Practices`, `SEO`, `Agentic Browsing`).

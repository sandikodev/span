# Website Auditing, Reversing & Agentic SEO Maintenance

This guide equips contributors and AI agents with a complete workflow for maintaining **[sandikodev.github.io/span](https://sandikodev.github.io/span/)** (`site` orphan branch + synced `main/docs/`) without regressions, SEO blindspots, or CSS/font bundle bloat.

---

## 1. Sync & Deploy Architecture (`main` ↔ `site`)

Understanding the two-branch pipeline prevents common mistakes where edits on `site` get overwritten by CI:

- **`main` branch** is the single source of truth for `README.md`, `CHANGELOG.md`, `runtimes.json`, `docs/guides/*.md`, and `assets/`.
- **`site` branch** hosts the Astro 5 + Starlight source (`astro.config.mjs`, components, `src/styles/custom.css`, `scripts/sync-docs.mjs`, `scripts/audit-site.mjs`).
- **`scripts/sync-docs.mjs`** runs on `predev`/`prebuild` (unless `SKIP_SYNC=1`) and:
  1. Copies `docs/guides/*.md`, `CHANGELOG.md`, and `runtimes.json` into `site-src`.
  2. Uses `sharp` to generate resized web derivatives (`favicon-48.png`, `apple-touch-icon.png`, `icon-192.png`, `icon-512.png`, compressed `social-preview.png`) in `public/brand/`.
- **CI Dotfile Rule (GitHub Pages Edge Case):** `actions/upload-pages-artifact@v5` skips dot-prefixed folders (such as `.well-known/`) unless `include-hidden-files: true` is set. Avoid placing required assets inside dotfiles without enabling that flag.

---

## 2. Static Build Reversing (`dist/` Inspection)

Never rely on guesswork after `astro build` — reverse and inspect the emitted `dist/` output directly.

Run the built-in static audit script from the `site` branch:

```bash
bun run sync -- --source ../span --target .
bun run check
SKIP_SYNC=1 bun run build
bun run audit
```

### What `scripts/audit-site.mjs` & Manual Reversing Catch

1. **Base64 Font Leaks inside Vite CSS Chunks (`assetsInlineLimit` Trap):**
   - Full `@fontsource/*` package imports include Cyrillic, Greek, and Vietnamese `.woff`/`.woff2` files under 4 KB, which Vite silently **base64-inlines** into CSS (`~55+ KB` of render-blocking bloat).
   - **Rule:** Declare explicit Latin-only `.woff2` `@font-face` rules in `src/styles/custom.css`, preload only critical above-the-fold weights (`Space Grotesk 600`, `IBM Plex Sans 400`) with `crossorigin` in `src/components/Head.astro`, and assert zero `data:font/` URIs in `dist/index.html`.
2. **Pagefind CSS Leaking into Critical CSS:**
   - Static `import '@pagefind/default-ui/css/ui.css'` merges `~15–23 KB` of modal-only search styles into every page's head CSS.
   - **Rule:** Import `@pagefind/default-ui/css/ui.css?url` in `Search.astro` and append `<link rel="stylesheet">` dynamically only when search warms or opens. Verify `dist/assets/ui.*.css` exists as an external chunk.
3. **Render-Blocking Stylesheets & Expressive Code:**
   - With `build.inlineStylesheets: 'always'` and `expressiveCode: { emitExternalStylesheet: false }`, verify zero `<link rel="stylesheet">` tags exist in `dist/**/*.html` except `media="print"`.
4. **Heading & Image Integrity:**
   - Starlight's splash `hero: { title: "" }` creates a hidden empty `<h1>` unless overridden in `src/components/Hero.astro`. Ensure every HTML page has **exactly 1 `<h1>`**, `<a href="#_top">` matches the real `<h1>`, and every `<img>` declares explicit `width`, `height`, and crisp WebP/resized sizing (`fetchpriority="high"` on critical logos/hero images).
5. **DOM Size & Depth:**
   - Keep landing page DOM openings well under `1,200` (inspect with an HTML tag walker) so Style & Layout TBT stays low on mobile devices.

---

## 3. Dynamic Browser Analysis (Multi-Viewport & Interactive State)

Visual and behavioral bugs hide behind static builds. Test locally against `bun run preview`:

1. **Three Key Breakpoints (Both Light & Dark Themes):**
   - **Mobile (`390×844`):** Check horizontal overflow (`scrollWidth <= innerWidth`), `44px` minimum touch target height, stacked release cards (`ReleaseList.astro` specificity vs `.span-table-wrap`), horizontal tab scroll fade, and splash `ThemeSelect` accessibility.
   - **Tablet (`768×1024` — Starlight's `50rem` / `800px` Seam):** Starlight hides its desktop sidebar/right-group below `800px` (`50rem`), often stranding splash pages without theme controls or collapsing grids into awkward stacks. Verify master-detail alignment (`MultiDeviceDiagram.astro`) and header height parity.
   - **Desktop (`1440×900`):** Verify above-the-fold composition, code block horizontal scrolling, and table width ergonomics (`--sl-content-width: 48rem`–`52rem` between sidebars).
2. **Zero-CLS Interactive State Transitions:**
   - Switching tabs in `MultiDeviceDiagram` (`Laptop` / `Lab PC` / `Server`) and `SpanControlSurface` (`Overview` / `Logs` / `CLI`) must produce `0px` bounding-height delta (`height` invariant).
3. **Keyboard, Reduced Motion & Contrast:**
   - Verify `Ctrl+K` / `Cmd+K` opens Search, awaits lazy Pagefind load, and focuses `<input>` cleanly; check `ArrowLeft`/`ArrowRight`/`Home`/`End` navigation on `role="tablist"`; audit `@media (prefers-reduced-motion: reduce)` and `@media (forced-colors: active)`.

---

## 4. Google Search Console, Sitemaps & AI Search Readiness

### Submitting Sitemaps on GitHub Pages Project Sites

- **Never submit the landing URL (`https://sandikodev.github.io/span/`)** in Google Search Console's *"Add a new sitemap"* field — GSC reports `0 of 0` discovered pages.
- Submit the XML sitemap URL instead:
  - `https://sandikodev.github.io/span/sitemap-index.xml` (index pointing to `sitemap-0.xml`), **or**
  - `https://sandikodev.github.io/span/sitemap.xml` (flat `<urlset>` alias generated at build time with `<lastmod>`, `<changefreq>`, `<priority>`, and `/404/` excluded).
- **`trailingSlash: 'always'` & Canonical Alignment:** `astro.config.mjs` must match GitHub Pages' trailing-slash behavior (`canonical="https://sandikodev.github.io/span/"`) and emit `<meta name="robots" content="noindex">` on `404.html`.

### GitHub Pages Root vs Subpath Constraints

- **Origin-root `robots.txt` & `llms.txt`:** Lighthouse checks `https://sandikodev.github.io/robots.txt` and `https://sandikodev.github.io/llms.txt` at the domain root (controlled by the user-site repository `sandikodev/sandikodev.github.io`), while `/span/robots.txt`, `/span/llms.txt`, and `/span/llms-full.txt` serve project-level crawlers and AI tools directly.
- **`llms.txt` & `llms-full.txt` Generation:** Both files are built dynamically from synced `docs/guides/*.md` + `runtimes.json` (`src/pages/llms*.ts`), guaranteeing AI coding agents never ingest stale commands.
- **GitHub Pages Cache Headers (`10m`):** GitHub Pages enforces `Cache-Control: max-age=600` at the CDN edge (`x-github-request-id`) and omits custom HTTP security headers (`COOP`, custom CSP). Minimize transfer byte weight (`~2 KB` WebP icons, inline SVG diagrams, Latin-only `.woff2`) so repeat and cold loads stay fast.

---

## 5. Recommended Agentic SEO Stack (Beyond Single-URL Lighthouse)

Lighthouse tests one URL at a time with synthetic throttling. For continuous, end-to-end SEO and DX maintenance across local dev and production:

| Layer | Local Dev (`localhost`) Tools | Production (`sandikodev.github.io/span/`) Tools |
| --- | --- | --- |
| **Rendering, Layout & Flows** | **Playwright MCP** / **Obscura** (live DOM geometry, `Ctrl+K` modal, Light/Dark contrast, `0px` tab CLS) | **Screaming Frog CLI** / **Crawlee** (site-wide canonicals, duplicate meta, redirect chains) |
| **Site-wide Crawling & Links** | **Unlighthouse** / **linkinator** / `bun run audit` (0 broken `/span/...` links across all routes) | Scheduled GitHub Actions link & asset integrity probes |
| **Performance & Core Web Vitals** | **Lighthouse CI** (`Mobile` + `Desktop` + `Agentic Browsing`) & Vite bundle inspection | **Chrome UX Report (CrUX) API** & **PageSpeed Insights (PSI) API** (28-day real user RUM data) |
| **Indexing & Search Queries** | `robots.txt`, `sitemap*.xml`, `llms.txt` local build assertions | **Google Search Console (GSC) API / MCP** (indexing coverage, crawl errors, query clicks/impressions) |
| **Structured Data & Logs** | JSON-LD syntax/field assertions (`SoftwareApplication`, `WebSite`, `BreadcrumbList`) | **SERP / Competitor APIs** (DataForSEO / Serper) & edge/proxy bot logs (`Googlebot`, `GPTBot`, `ClaudeBot`) |

---

## 6. Search Console "Page resources: Other error"

URL Inspection > *Crawled page* > *Page resources* may list fonts and images as **Other error** even though each URL returns HTTP 200 with the right `content-type` (check with `curl -I`). Googlebot often skips non-essential fonts and images during a normal crawl, and Google labels that "Other error". It does not affect indexing of the text. Use **Test Live URL** to confirm the live render loads them.

As a cheap precaution against any tooling that treats a leading underscore as private (Jekyll-style rules), the build output folder is `assets/` instead of `_astro/` (`build.assets` in `astro.config.mjs`).

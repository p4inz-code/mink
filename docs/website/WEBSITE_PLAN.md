# Plan: the MINK website on GitHub Pages

**Status:** Built 2026-12-13 in `site/` (seven languages, release centre, report form; see `tools/build_site.ps1` and `tools/check_site.ps1`). The text below is the first plan; where it differs, the site wins.

**Earlier status:** Plan. The owner has chosen the address and the look (2026-11-22). Nothing here is built yet.

## Goal

A fast, plain site that makes a visitor understand MINK in ten seconds and install it in thirty. The
model is the feel of nodejs.org: a big plain headline, two obvious download buttons, a real code sample,
and short sections. Same pattern, our own look.

## Look

- Taken from the MINK design system (`assets/brand/`): black and white with grey. The palette is Ink
  `#1C1D21`, White `#FFFFFF`, Fold `#3A3C44`, Edge `#45474F` and Paper `#F4F4F2`. No colour accent.
- The owner's direction: a little grey gradient, like liquid metal or glass. That goes on surfaces only:
  a soft brushed-metal sheen on cards and buttons, glass-style panels with a thin light edge, and a
  faint highlight that follows the pointer.
- The logo itself is never given gradients, outlines or shadows. The brand rules forbid it, so the logo
  stays flat, as supplied.
- The white MINK symbol sits behind the hero as a faint watermark, as in the setup window.
- Fonts: Atkinson Hyperlegible Next for text, Familjen Grotesk for headings, bundled with the site.
- Motion: slow and small, and off when the visitor asks for reduced motion.
- Works with no JavaScript for reading. No trackers, no cookies, no third-party requests.
- Readable at large text sizes and on a phone. Contrast checked against WCAG AA.

## Pages

| Page | What is on it |
|---|---|
| **Home** | Headline, one sentence, two buttons (Download for Windows, Read the docs), a real program with its output beside it, six short feature blocks, a line about the license and credit |
| **Download** | Setup file, portable zip and `npm i -g`, each with its SHA-256, a note that files are unsigned, and how to check a hash |
| **Learn** | Getting started in ten minutes, the language basics, the standard library reference, from the docs already in the repository |
| **Examples** | The twelve test apps once they exist, each with source, a screenshot or output, and run instructions |
| **Tools** | `mink fmt`, `mink lsp`, the VS Code extension, file association, `mink setup` |
| **Why MINK** | `docs/WHY_MINK.md`, including what MINK does not claim |
| **Releases** | The changelog |
| **About** | Atharva Patil, P4inz Interactive Labs, license, how to report a problem |

### Home page, top to bottom

1. Headline: what MINK is, in plain words. No "blazing", no "revolutionary".
2. Download buttons with the current version and Windows 10 and newer.
3. Code sample (the 55 program) beside the commands that build and run it.
4. Six blocks: one small `.exe`; clear errors; one format; editor support; Windows file support; a
   standard library with files, JSON, SQLite, HTTP and threads.
5. "Honest limits": Windows only, young, you manage memory, unsigned.
6. Footer: GitHub, releases, issues, license, credit.

## How it is built

- Static HTML and CSS, written by hand at first. The docs pages come from the Markdown in `docs/`.
- When the `sitegen` test app exists, the site is built with it, so MINK builds its own website.
- Lives in a `site/` folder on the main branch, published with a GitHub Actions workflow to GitHub
  Pages. The address is `https://p4inz-code.github.io/mink/` until there is a custom domain.
- Pages is not switched on for the repository yet. The repository owner turns it on in Settings, or we
  add the workflow and it deploys once enabled.
- Download links point at GitHub Releases. Hashes are copied from the release files by a script, never
  typed by hand.

## Content rules

- Every claim on the site is something we ran. No speed claims until `bench` has numbers.
- No stock phrases or hype. Short sentences, plain words.
- Text goes through the same plain-language check as the rest of the project.
- Say clearly that there is no browser or mobile target.

## Steps

| Step | Work | Done when |
|---|---|---|
| W1 | Design tokens, fonts, header, footer, home page | Home page looks right on a laptop and a phone |
| W2 | Download page with real hashes from the release | Every link works and every hash matches |
| W3 | Learn pages built from `docs/` | Navigation works with no JavaScript |
| W4 | Why MINK, Tools, Releases, About | All pages reviewed for accuracy |
| W5 | GitHub Actions deploy, search-engine and sharing tags, a social preview image | The site is live and shares well on Discord |
| W6 | Examples page | Filled in as test apps are finished |

## Decided

- Address: `https://p4inz-code.github.io/mink/` for now.
- Look: the MINK design system, black and white with a liquid-metal and glass feel on surfaces.

## Still open

1. English only?
2. Turn on GitHub Pages in the repository settings yourself, or should I try with the GitHub command line?
3. Should the setup window move to the same palette? It uses a teal accent today, which is not in the MINK palette.

## Phase 2: what makes the site worth sharing (2026-11-22)

The home page is done and built by a MINK program. These are the next items, in order. Each one has a
"done when" that can be checked.

| # | Item | Why | Done when |
|---|---|---|---|
| P1 | **Copy buttons** on code samples, commands and hashes | Expected on a developer site | Works with a keyboard and a touch screen; the page still works with JavaScript off |
| P2 | **Deploy workflow, WOFF2 fonts, lighter watermark, font preload** | Speed and a live address | Pages builds from `main`; home page transfers under 300 KB; Lighthouse performance 95 or more |
| P3 | **Hosted Learn pages**: getting started, language basics, standard library | The docs should not send visitors to GitHub Markdown | Built by `sitegen` from `docs/`; side navigation; every internal link checked |
| P4 | **Terminal demo**: a 20-second replay of a real session | The most memorable thing on a language site | Text taken from a real run; pause, replay and skip; no outside player; respects reduced motion |
| P5 | **What's new and roadmap strip** | Shows the project moves | Release notes pulled from `CHANGELOG.md`; roadmap lists only what is planned |
| P6 | **Real screenshots**: setup window, Explorer icon and right-click menu, VS Code | Proof beyond mockups | Taken after the clean-install test; no mockups left |
| P7 | **Examples page** | The twelve test apps as proof | One card per finished app with source, output and run steps |
| P8 | **Benchmarks page** | The first thing developers ask for | Real numbers from `bench`, losses included; method and machine stated |
| P9 | **"Why not Go, Rust or Zig?" FAQ** | People will ask | Honest, and says when to pick the other language |
| P10 | **Brand and press page** | Professional, and protects the credit | Logo downloads and the usage rules from `assets/brand/` |
| P11 | **Release feed (RSS), GitHub Discussions on** | Somewhere to follow and to ask | `feed.xml` builds from the changelog; Discussions enabled by the owner |
| P12 | **winget** in the install options | One command for Windows users | Manifest accepted by `winget-pkgs` |
| P13 | **Accessibility and no-JavaScript audit** | A top-tier site must work for everyone | Lighthouse accessibility 100; every page usable with JavaScript off; checked at phone, tablet and desktop widths |
| P14 | **Hash and size automation** | Numbers can never go stale | `tools/build_site.ps1` reads them from the release files |

Order: P2, P1, P14 (quick), then P3 and P4, then P5. P6, P7 and P8 wait for the clean install, the apps and
`bench`. P9 to P12 fill in around them.

Rules: nothing on the site that was not run; no speed claims before P8; plain language throughout.

## Phase 3 (2026-12-03): decided by the owner, and the downloads page

- **Hosted docs with search** (was item 1) and the **GitHub Pages go-live**: next working day.
- **Real screenshots** (was item 2): mockups stay for now. They are replaced when 1.1.0 has real things to show.
- **Code signing:** dropped. The site says the files are not signed and does not promise anything about it.
- **Flagship demo** (was item 5): made for 1.1.0, see [`../roadmap/V1_1_0_PLAN.md`](../roadmap/V1_1_0_PLAN.md).
- **Downloads page:** planned below.

### The downloads page (`download.html`)

A page of its own, linked from the header, the hero and the footer, because "where do I get it and is it safe" is
the first question and the home page section is only a summary.

| Part | What is on it | Where the data comes from |
|---|---|---|
| Latest release | Version, date, size, a primary Download button, what is new in two lines | `tools/update_site_data.ps1`, from the newest GitHub release |
| Choose how to install | Setup file, portable zip, npm, winget (once published), build from source. One short paragraph and one command for each | Written once |
| Verify it | The SHA-256 of every file with a copy button, and the PowerShell command to check it. Plain statement that the files are not code-signed and why Windows may ask to confirm | The `.sha256` files of the release |
| System requirements | Windows 10 or newer, 64-bit, no administrator rights, about 6 MB of disk | Written once, checked by the release gates |
| Upgrade and remove | `mink upgrade`, side-by-side versions with `mink use`, removal from Apps and features, and what setup leaves behind (nothing outside its folder, your registry entries removed) | Docs |
| All releases | A table of every release: version, date, notes link, setup file, zip, checksums. Newest first, the first row is the latest | `gh api repos/p4inz-code/mink/releases`, written to a data file at build time |
| Release feed | A link to `feed.xml`, generated from the same data instead of by hand | Same |

Built by `sitegen` from a template and the generated data, like the other pages.

**Done when:**
1. Every link and every hash on the page is generated from the real release files, and a script check fails the
   build if a hash does not match the file at its link.
2. The release table lists every release on GitHub with no gaps.
3. A person can go from the home page to a verified install in three clicks.
4. The page works with JavaScript off, on a phone, and with a keyboard.
5. `feed.xml` is generated and validates.

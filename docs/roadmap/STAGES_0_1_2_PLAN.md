# Plan: stages 0, 1 and 2 in one go

Written 2026-12-13. Detail for the first three stages of the [maturity roadmap](MATURITY_ROADMAP.md). It follows
[RULES.md](../../RULES.md): every milestone is pushed the day it is finished, each stage ends on `main`, and
activity is real work. A release, an npm publish or an announcement still waits for the owner's say-so.

## Decisions from the Q&A (2026-12-13)

Full log: [STAGES_0_1_2_QA.md](STAGES_0_1_2_QA.md). It changes the plan below like this:

- **Order:** the installer and the website come first and must both be solid. Language work (stage 1) starts
  after that. After stage 2, Windows keeps maturing to an audited Python-grade level; then the browser target;
  then Linux x86-64.
- **No separate 1.0.6.** Stage 0 ends in one release that holds the bug fixes, the new installer and the site.
  Small patches follow it.
- **Site:** the glass look stays as an owner-approved exception for the website. The site gains the full
  compiler-trace look (line gutters, byte-offset rulers, a hex edge from real `hello.exe` bytes, compile-stage
  labels). The installer stays black and custom.
- **Doctor:** grouped by area; fixes in three risk groups (Safe, Careful, Risky) with one Fix all per group;
  offers every action on an old MINK earlier on PATH (show, reorder, remove), each tested with real data.
- **Support:** one GitHub-issue button plus the email as plain text.
- **Installer languages:** English, Hindi, Spanish, Simplified Chinese, Brazilian Portuguese, French, German and
  Japanese. Nothing ships in a language a person has not reviewed.
- **`ui`:** every widget drawn by MINK through GDI, no Windows controls. Callbacks have no time cap: 1.1.0 waits for `ui`.
- **Dogfood:** MINK is used in the owner's own projects: a small tool, MINK's dev tools and a tray utility.
- **Registry:** a public GitHub index. First ten packages written in MINK.
- **Compatibility:** old behaviour keeps working with a warning for two minor releases, then is removed in 1.3.
- **Accounts:** the owner creates the Marketplace and winget accounts when told. I prepare the files.
- **Testing:** the owner's college PC, Windows Sandbox, and this PC. The Linux system on this PC is not used
  until the owner permits it.
- **Audits at every gate:** tests, benchmarks and docs truth; code and security review; accessibility and visual
  audit; a clean-machine run.

## How every stage runs

1. Cut the stage branch from `main`.
2. Work in milestones. A milestone is small enough to finish in a day or two and ends with: tests that fail
   without the change, the changelog line, a commit, a push to the stage branch.
3. **Audit at the end of the stage, before `main`:**
   - full `cargo test` and the twelve test apps, with `git status` checked for stray changes;
   - `/code-review` on the stage diff, and `/security-review` for anything that downloads, runs or registers
     something (installer, update check, registry);
   - the benchmark run (`testapps/bench`), compared with the last release: nothing slower;
   - docs: changelog, known-limitations, README, website and the docs pages say the same thing; every code
     sample on the site was run;
   - a clean-machine run by the owner on Windows 10 and 11 for anything that touches install.
4. Fix what the audit finds, push, then fast-forward `main` and push. The Pages deploy runs from `main`.
5. Release only on the owner's word.

## Stage 0: the foundation, installer A and the site (branch `next-1.0.7`)

Goal: the bug fixes the test apps found are released, and the setup file can diagnose and repair an install.

| # | Milestone | Done when | Test |
| --- | --- | --- | --- |
| 0.1 | Cut `next-1.0.7`; changelog entry for 1.0.6 | branch pushed | none needed |
| 0.2 | Doctor engine in `src/installer/` behind the host trait: install folder, manifest files (SHA-256), PATH once and no older MINK first, file type and icon, VS Code extension version, stdlib matches the manifest, other MINK installs found, temp and disk space | a `Check` list with states ok, warning, problem and an optional fix id | one test per check against a temp install |
| 0.3 | Doctor fixes: each fix runs through the same staging and rollback as install | every fix repairs its check and a failed fix leaves the files unchanged | break-then-fix test per check; interrupted-fix test |
| 0.4 | Doctor page in the setup window: report first, a Fix button per item, "Fix all" last | page renders, buttons call the fixes, nothing changes before a click | browser test through the local API |
| 0.5 | Maintenance page: repair, change options (PATH, file type, context menu, VS Code, shortcuts), remove | each option can be switched without a reinstall | change-option tests on a temp install |
| 0.6 | Remove report: what was deleted and what was kept | report matches the real disk after removal | test compares the report with a directory walk |
| 0.7 | Support report: Windows build, versions, log tail, Doctor results; user name and profile paths replaced; buttons for the email and a prefilled GitHub issue | the text never contains the user name or profile path | redaction tests with awkward paths (spaces, non-ASCII) |
| 0.8 | Silent switches for every option, documented with exit codes in `docs/implementation/INSTALLER.md` | every GUI choice has a switch | silent install, repair, remove tests; exit codes asserted |
| 0.9 | Bug fixes from the friction log that are not yet in a release (SQL, base64, share mode, `mink explain` gap are already fixed; re-check the log for open items) | friction log has no open bug | one regression test each |
| 0.10 | Docs and site: installer page, Windows installation guide, FAQ about repair; rebuild the site | pages match the behaviour | link and sample check |
| 0.11 | Site redesign to the Q&A: compiler-trace look (gutters, rulers, a hex edge from real `hello.exe` bytes, stage labels) on top of the approved glass look; plain-language pass | no placeholder data anywhere; every figure from a file | visual, mobile and accessibility audit |
| 0.12 | Installer languages: text moved out of the code; eight languages, each reviewed by a person who reads it | language switch works and every string exists in all eight | a test that every key exists in every language |
| 0.13 | The 1.0.7 release candidate: one release with the fixes, the new installer and the site | owner runs it on the college PC and a sandbox | clean-machine run |

**Stage 0 audit extras:** the Doctor and fixes touch the registry (HKCU only) and files, so the security review
covers path handling (`..`, junctions, long paths, paths with spaces and non-ASCII), and the rule that no fix
writes outside the install folder and HKCU.
**Gate:** all tests pass; the owner runs install, change, repair, remove on clean Windows 10 and 11; `main`
updated; 1.0.6 is ready to release when the owner says so.

## Stage 1: 1.1.0, "you can ship an app" (branch `next-1.1.0`)

Follows the order in [V1_1_0_PLAN](V1_1_0_PLAN.md). Milestones are cut into pushable pieces.

| # | Milestone | Done when |
| --- | --- | --- |
| 1.1 | **Callbacks C1:** a pool of 16 thunks and the shared trampoline in the code section (`rt_callback`, `rt_callback_free`) | `EnumWindows` callback test passes |
| 1.2 | **C2:** the other five tests in [CALLBACKS_AND_UI_PLAN](CALLBACKS_AND_UI_PLAN.md) (timer, window procedure, pool exhaustion, error inside, alignment) | all six pass; the leak report counts unreleased slots |
| | No time cap on callbacks (owner decision): if they run long, the rest of the stage waits, and the owner is told in the changelog | |
| 1.3 | `ui` core: window, event loop, label, button | a program under 150 KB shows a window and answers clicks |
| 1.4 | `ui` widgets, all drawn by MINK with GDI (no Windows controls): text box, checkbox, list, progress bar, timer, paint hook, tray icon | tray demo runs |
| 1.5 | **Memory ergonomics:** intrinsics and user functions accept `&Str` | the test apps need fewer `rt_str_free` calls |
| 1.6 | Path-sensitive ownership check | the free-then-assign-in-both-branches case compiles |
| 1.7 | Scoped helper so a temporary is freed at the end of its block | measured: the twelve apps use at least half as many `rt_str_free` calls, still no leak report |
| 1.8 | **Faster arrays:** drop checks that are proven safe; loop counters in registers | benchmark sieve within 2 times of Go; no safety test regresses |
| 1.9 | **Real modules:** a namespace per file, `module::name`, enforced `pub`, compatibility mode with a warning | two modules with the same function name work; a private name is refused |
| 1.10 | HTML builder and templating in the standard library; `sitegen` and `mdgen` become short programs on top | the site builds with the new programs, output identical |
| 1.11 | **`mink doc`** | docs generated from source comments for the standard library |
| 1.12 | **Debug information:** PDB with lines and function names | a debugger steps through MINK source |
| 1.13 | **Registry v1:** `mink pack`, `mink install <name>`, index on GitHub | a package installs by name and is checked by hash |
| 1.14 | Library additions driven by the demo: command-line parsing, INI and TOML, dates and time zones, registry, clipboard, notifications, services | the script-to-program demo works |
| 1.15a | **Dogfood:** a small tool from the owner's projects, MINK's own dev tools and a tray utility rebuilt or written in MINK | each runs for real use, not as a demo |
| 1.15 | **Flagship demos:** script to program, tray utility, how a compiler works; each with README, test, size and build time | demos pass in the test suite |
| 1.16 | **MINK-written setup window** (option C of the installer plan) replaces the Edge window, Edge kept as fallback | setup runs with no browser; installer tests pass against it |
| 1.17 | Distribution: winget manifest, VS Code Marketplace listing (needs the owner's publisher account), `mink upgrade` side by side | `winget install` works on a clean machine |
| 1.18 | Real screenshots and the demo replay on the site; hosted docs regenerated | mockups replaced |

**Stage 1 audit extras:** callbacks run code from Windows' threads, so review stack alignment, re-entrancy and
the slot table; the modules change needs the twelve apps plus all `examples/` as the compatibility suite;
`mink install` downloads and unpacks files, so the security review covers hash checks, path traversal in
archives and what a package may write.
**Gate:** the eight release gates in V1_1_0_PLAN, in full. The cut line if time runs short: 1.1 to 1.9 and 1.11
(callbacks, `ui`, memory, arrays, modules, docs) with everything else moving to stage 2.

## Stage 2: 1.2, "tools people build with" (branch `next-1.2`)

| # | Milestone | Done when |
| --- | --- | --- |
| 2.1 | Installer B: Versions page (list, install, switch, remove) built on `mink use` | tests for switching and removing the active version |
| 2.2 | Update check, on click only: PowerShell reads the releases feed; downloads the file and its `.sha256`; refuses a wrong hash | wrong hash refused, right hash proceeds (fake host) |
| 2.3 | Starter project: create `hello`, build, run, open in VS Code, show `mink explain` on a first error | end-to-end test on a temp folder |
| 2.4 | Offline bundle: one setup file carrying everything | installs with the network off; size measured and then published |
| 2.5 | Ten useful packages written and published in the registry (for example: argument parsing, INI/TOML, table printing, a small HTTP router, markdown, CSV tools, a logger, a progress bar, a test helper, a file watcher) | each has docs, tests, an example; installable by name |
| 2.6 | Timing and profiling output: `mink run --time`, and a call-count profile for a program | documented, with a test |
| 2.7 | Language server: code actions, workspace symbol search, semantic highlighting | LSP tests |
| 2.8 | Learning: a guided tour and an example for every standard module | every example is run by the test suite |
| 2.9 | Contributor guide that works: a clean-clone walkthrough, labelled "good first" issues, GitHub Discussions on, a contributors page on the site (Discord only after more than 20 contributors) | an outside person completes the walkthrough |
| 2.10 | Showcase page for tools other people built; the first outside contributions merged | five outside people have shipped something |
| 2.11 | Accessibility pass on the setup window and the site | keyboard-only run; labels on every control |

**Stage 2 audit extras:** the update check and the registry are the two places MINK fetches code from the
network, so both get a threat model written down: what is downloaded, who signs off the hash, what happens on
a mismatch, what a malicious package can and cannot do.
**Gate:** the roadmap gate for 1.2 is met; `main` updated.

## After stage 2 (owner decision, 2026-12-13)

Stages 3 and 4 of the [maturity roadmap](MATURITY_ROADMAP.md) finish making Windows mature at an audited,
Python-grade level. Only then: first the browser target (WebAssembly, with an in-browser playground), then Linux
x86-64 ([the Linux plan](LINUX_X86_64_IMPLEMENTATION_PLAN.md)). Each gets its own Q&A round first. The Linux system
on the owner's PC is not used until the owner permits it.

## The push schedule

- Each numbered milestone is its own commit, pushed to the stage branch the same day. A large milestone is
  split into commits at natural steps (tests first, then the change, then docs).
- Documentation, test and site work are milestones too and are pushed on the same terms.
- At each stage gate: fast-forward `main`, push, confirm the Pages deploy succeeded.
- The tool that pushes is `git push`; nothing is force-pushed and no history is rewritten.

## Risks

- Stage 1 is the largest. Callbacks are the biggest unknown; the decision point above caps the damage.
- Changing ownership and modules can break old programs; the compatibility mode and the test apps guard that.
- The owner's PC crashes `rustc` on release builds. Release files need retries or a second machine.
- The Marketplace and winget need accounts and approvals that only the owner can give.

## Progress (updated 2026-12-13, during the unattended run)

Stage 0 is on `main` (branch `next-1.0.7`). Stage 1 and the first half of stage 2 are on `next-1.1.0`, and `main` is fast-forwarded to it after each milestone.

| Milestone | State | Where to look |
| --- | --- | --- |
| 0.2 to 0.8 Doctor, fixes, window pages, maintenance, remove report, support report, silent switches | Done and tested | `src/installer/`, `docs/implementation/INSTALLER.md`, `docs/roadmap/STAGE_0_AUDIT.md` |
| 0.9 Friction log has no open bug | Done | `docs/testing/FRICTION_LOG.md` |
| 0.10 Docs and site | Done | `docs/language/WINDOWS_INSTALLATION.md`, `site/` |
| 0.11 Site compiler-trace look | Done (home page checked; other pages and phone widths not) | `site/style.css`, `tools/build_site.ps1` |
| 0.12 Installer languages | **Mostly done.** Every sentence goes through one function, eight languages (English plus seven catalogs in `assets/installer/lang/`), a picker in the window, a test that every sentence exists in every catalog with the same placeholders. All seven translations are marked "not yet read by a person" in the window until the owner has them reviewed. Doctor results and progress lines still come from the program in English | Server-side texts need keys; owner review of translations |
| 0.13 Release candidate | **Not started.** Version is still 1.0.5 in `Cargo.toml`; needs the owner's clean-machine run | `docs/roadmap/OWNER_TODO.md` |
| 1.1, 1.2 Callbacks | Done and tested against real Windows | `tests/callbacks.rs`, `docs/language/CALLBACKS.md` |
| 1.3, 1.4 `ui`: window, label, button, check box, progress bar, text box, timer, list | Done; driven through real windows in `tests/ui_window.rs`. Tray icon, hide and show, popup menu (drawn by MINK): done, driven by `tests/ui_tray.rs`. Tray notices (`ui_notify`) done. Tab, scrolling lists, text selection, custom tray picture: not done | `stdlib/ui.mink`, `examples/ui_counter`, `examples/ui_form`, `examples/ui_tray` |
| 1.5 Memory: intrinsics accept `&Str` | Done | `tests/borrowed_strings.rs` |
| 1.6 Path-sensitive ownership join | Done | `tests/ownership_paths.rs` |
| 1.7 Scoped temporaries | **Not done** (compiler change, needs design) | |
| 1.8 Faster arrays | Partly done: no runtime lock while single-threaded, and inline checked loads and stores inside the last validated block. Sieve 56 to 27 ms (Go 14.5; goal was within 2 times). Loop counters in registers (the `loop` and `collatz` benchmarks) not done. The published benchmark page has not been re-measured | `tests/memcache.rs`, `CHANGELOG.md` |
| 1.9 Real modules and `pub` | **Scoped, not built.** Today every module is flattened into one namespace before analysis (`check_multi_module` in `src/driver.rs`), `pub` is recorded but only checked for `use` lines, and a qualified call such as `a::secret()` compiles whether or not `secret` is `pub`. Real namespaces need a rename-and-rewrite pass over every expression kind, a compatibility rule so the standard library's unqualified names keep working, and new diagnostics. That is a language change of its own and is the first item of the next stage, ahead of a public registry | Design before code; the registry notes list the clash risk |
| 1.10 HTML builder | Library done (`mod html`). `sitegen` and `mdgen` have not been rewritten on top of it | `stdlib/html.mink` |
| 1.11 `mink doc` | Done | `src/doc.rs`, `docs/toolchain/DOC_COMMAND.md` |
| 1.12 Debug information | **Not started** | |
| 1.13 Registry v1 | **Done, offline-tested.** `mink pack`, `mink search`, `mink add <name>` from an index (folder, file or web address via `curl.exe`), SHA-256 checked before unpacking, path rules, name/version cross-check. The public index repository `p4inz-code/mink-registry` does not exist yet (owner decision). `mink install` does not yet fetch missing registry packages; `add` is the install-by-name command | `src/package/registry.rs`, `tests/registry.rs`, `docs/toolchain/REGISTRY.md` |
| 1.14 Library additions | Done: `mod cli`, `mod ini`, `mod winreg`, `mod html`, time zones in `mod time`, `mod clip` (Unicode clipboard, tested against PowerShell), tray notices in `ui_notify`. Found and fixed on the way: the unsigned-byte helper in `winreg` and `clip` was wrong for bytes of 128 and up. TOML reading and services: not done | `stdlib/`, `tests/clip_lib.rs` |
| 1.15 to 1.18 Demos, MINK-written setup window, distribution, real screenshots | **Not started** | |
| Stage 2 | **In progress.** Done: 2.1, 2.2, 2.3, 2.4, 2.6, 2.7 (partly), 2.8 (partly), 2.9 (partly), 2.11 (partly), the audit extra. Not done: 2.5 ten packages (needs the registry repository), 2.10 showcase (needs outside contributors) | see the Stage 2 progress table below |

The full test suite (121 suites) passes on `next-1.1.0` with `NoDefaultCurrentDirectoryInExePath` unset.

## Website direction (owner, added during the unattended run)

To be planned in its own session once Stage 2 is done and audited, before Stage 3 work on the site begins:

- The website becomes **independent and full-stack**: everything a user needs is managed on the site itself (docs, downloads,
  packages and the registry index, versions, news, account-free tools). The GitHub repository is only where the user is
  sent for **issues and major things**.
- **Support and contact:** "open an issue" is the main route and is promoted more than email everywhere (installer Help,
  site footer, docs, error messages). Email is shown only for **major problems** (security, legal, anything not suited to a
  public issue). The installer already follows this order (issue button first, email as plain text).
- Planning questions to ask then: hosting and backend choice (the owner decides), what needs a server (registry upload,
  search, accounts or none), how the issue form is pre-filled from the site, and how the site stays free to run.

## Stage 2 progress (unattended run)

| Item | State | Where |
| --- | --- | --- |
| 2.3 Starter project | Done: `mink new <name>` makes a folder that runs; the VS Code and `explain` steps are in its README | `tests/new_project.rs` |
| 2.6 Timing | `mink run --time` done. The call-count profile is not built | `tests/run_time.rs` |
| 2.8 Learning | Tour document and an example set run by the suite; a dedicated example for every module is not yet complete (`tls`, `network`, `httpserver`, `zip`, `zlib`, `sqlite` and `csv` are covered by the existing network, compression and database examples and their own suites, not by a tour step) | `docs/language/TOUR.md`, `tests/learning_examples.rs` |
| 2.1 Versions page | Done: Maintenance has a Versions screen (list, make default, remove); the default and the only version cannot be removed; translated in all seven languages. | `tests::the_versions_page_lists_switches_and_removes_only_what_is_safe` |
| 2.2 Update check | Done: Maintenance has Check for updates; contacts GitHub only on the click; downloads only from the project's release address, keeps a file only if its SHA-256 matches the `.sha256` beside it; the new setup is not started automatically. Not tested against the live feed (no release has the `.sha256` file yet) | `src/installer/update.rs`, `tests::the_update_check_downloads_only_a_file_whose_hash_matches` |
| 2.7 Language server | Partly done: workspace symbols and a format code action. Semantic highlighting and per-error quick fixes are not built | `src/lsp/tests.rs`, `docs/toolchain/LANGUAGE_SERVER.md` |
| Stage 2 audit extra | Done: threat model for the update check and the registry | `docs/security/NETWORK_FETCH_THREAT_MODEL.md` |
| 2.9 Contributor guide | Partly done: clean-clone walkthrough in `CONTRIBUTING.md`, support wording issue-first. Labels, Discussions and the contributors page need the owner or the new website | `CONTRIBUTING.md`, `SUPPORT.md` |
| 2.11 Accessibility | Setup window measured: names, contrast, target size, focus, landmarks (see `docs/implementation/INSTALLER.md`). The site and a screen reader run are not done | `docs/implementation/INSTALLER.md` |
| 2.4 Offline bundle | Already true by design and now guarded: the setup file carries everything (the 1.0.5 setup file measures 4.1 MB, the portable zip 2.0 MB); `tests/offline_install.rs` fails if the install, repair, remove or Doctor code or any kit script gains a network call, or the window reaches the network outside the update screen | `tests/offline_install.rs` |
| Stage 3 (start) | Compatibility promise written | `docs/language/COMPATIBILITY_PROMISE.md` |
| 2.5, 2.10 | Not started (2.5 needs the registry repository; 2.10 needs outside contributors) | |

**Stage 2 gate check (full suite):** 141 suites; the only failure was a timing flake in `tests/ui_tray.rs` (a desktop notice can take focus and close the popup menu, which is correct behaviour). The test now reopens the menu; it passed five runs in a row. Open stage 2 items: 2.5 ten packages, 2.10 showcase, parts of 2.7/2.8/2.9/2.11.

## Stage 3 state (2026-12-13)

Full suite: 144 suites, 3977 tests, none failing.

| Stage 3 gate item | State |
| --- | --- |
| Compatibility promise for source code | Done (`docs/language/COMPATIBILITY_PROMISE.md`) |
| `mink lsp` with code actions and workspace search | Done |
| A debugger session that steps through MINK source | Done for lines and call stacks (`mink build --debug`, `tests/debug_info.rs`). Variable values are not recorded |
| Installer C: accessibility, languages, winget live | Languages done. High contrast added; a screen reader run is the owner's. winget manifest validated; submitting it is the owner's |
| 50 programs from outside contributors | **Not met.** It needs other people |
| Real modules (carried over from 1.9) | Partly: `pub` hides items from `module::name` and `use`. Modules still share one namespace |

So Stage 3 is as far as it can go without the owner and outside contributors; its gate is **not** fully met.

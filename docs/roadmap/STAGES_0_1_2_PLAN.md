# Plan: stages 0, 1 and 2 in one go

Written 2026-12-13. Detail for the first three stages of the [maturity roadmap](MATURITY_ROADMAP.md). It follows
[RULES.md](../../RULES.md): every milestone is pushed the day it is finished, each stage ends on `main`, and
activity is real work. A release, an npm publish or an announcement still waits for the owner's say-so.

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

## Stage 0: 1.0.6 and installer A (branch `next-1.0.7`)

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
| | **Decision point:** if 1.1 and 1.2 took longer than about a week, `ui` moves to 1.2 and the rest of the stage goes on | owner told in the changelog |
| 1.3 | `ui` core: window, event loop, label, button | a program under 150 KB shows a window and answers clicks |
| 1.4 | `ui` widgets: text box, checkbox, list, progress bar, timer, paint hook, tray icon | tray demo runs |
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
| 2.9 | Contributor guide that works: a clean-clone walkthrough, labelled "good first" issues, GitHub Discussions on | an outside person completes the walkthrough |
| 2.10 | Showcase page for tools other people built; the first outside contributions merged | five outside people have shipped something |
| 2.11 | Accessibility pass on the setup window and the site; second language for the installer if the owner picks one | keyboard-only run; labels on every control |

**Stage 2 audit extras:** the update check and the registry are the two places MINK fetches code from the
network, so both get a threat model written down: what is downloaded, who signs off the hash, what happens on
a mismatch, what a malicious package can and cannot do.
**Gate:** the roadmap gate for 1.2 is met; `main` updated.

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

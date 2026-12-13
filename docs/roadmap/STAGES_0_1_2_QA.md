# Question and answer log for stages 0 to 2

Started 2026-12-13, following rule 4 of [P4INZ_RULES.md](../../P4INZ_RULES.md). Each answer is the owner's own.
A question without an answer is marked open. Answers change [STAGES_0_1_2_PLAN.md](STAGES_0_1_2_PLAN.md) when the
round ends.

## Round 1

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 1 | The standing rules ban glass, glow, pill buttons and hover lift. What happens to the site look? | Keep the glass look | Written as an owner-approved exception for the MINK website (not for the installer, which stays black and custom). |
| 2 | One signature element for MINK, if we redesign? | Compiler-trace marks (line gutters, byte-offset tick rulers, hex-dump edges) | Added to the site next to the glass look, as the product's own mark. |
| 3 | How does the Doctor show problems? | Grouped by area | Doctor rows are grouped (Files, Windows, Editor, Other installs). State is still written in words. |
| 4 | Does the support report open mail and GitHub? | GitHub issue only | One button opens a prefilled issue. See round 2 for the email. |

## Round 2

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 5 | Release 1.0.6 first, or fold it in? | Not now. Build the installer properly first, then release small patches after. | No separate 1.0.6 release. The fixes ship with the installer work. Stage 0 ends in one release after the installer is solid. |
| 6 | Show the support email in the window? | Yes, as plain text | Email shown as text on the Failed and Support pages, next to the issue button. |
| 7 | Another MINK earlier on PATH? | Offer every possible action, and every action must really work, tested with real data, no placeholders | Doctor offers: show, reorder PATH, remove the old copy. Each has a test on a real temp install. |
| 8 | What does Fix all do? | Fixes are sorted into risk categories, with one Fix all (confirmed in round 3: one per risk group) | Doctor groups fixes as Safe, Careful, Risky; each group has its own Fix all and says what it changes. |

## Direction given during round 2 (owner)

1. First make the foundation very strong: the installer and the site, both fixed and fine.
2. Once the current state is perfectly fixed, restart development on the frozen Linux port and other areas, to
   compare with and grow towards Python and C++ as a mature language.
3. Plan all the phases now and finish the Q&A first.

Effect: the plan gets a stage after 1.2 for Linux and other platforms (see the maturity roadmap), and the order
of the first stages is installer and site first.

## Round 3

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 9 | One Fix all per risk group, or one for Safe only? | One per risk group | As in row 8. |
| 10 | Clean Windows machines to test on? | This PC and the owner's college PC (Windows). A Linux system also exists on this PC and must not be used until the owner permits. | Clean-machine runs on the college PC and in Windows Sandbox. Linux is off limits until the owner says so. |
| 11 | Website redesign timing? | In stage 0, with the installer | The site work ships at the stage 0 gate. |
| 12 | What comes after stage 2? | First Linux x86-64 (later changed, see round 8) | Superseded by row 29. |

## Round 4

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 13 | How should `ui` draw widgets? | Draw everything ourselves, and use MINK in the owner's own projects to prove it is usable | Custom-drawn widgets (no Windows controls). A dogfood milestone is added. |
| 14 | Drawing method for the first `ui`? | GDI first | `ui` v1 draws with GDI through `rt_sys_call`. |
| 15 | Where does the registry live? | A GitHub repository index | `mink install` reads a public index repo. |
| 16 | Who creates the accounts (Marketplace, winget)? | The owner, when told | I prepare the files and give exact steps. |

## Round 5

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 17 | Which projects to build with MINK first? | A small tool from the owner's list, dev tools for MINK itself, a Windows tray utility ("Not yet" was also ticked and is treated as not applying) | Three dogfood targets. The exact small tool is open. |
| 18 | If callbacks take longer than a week? | Wait for callbacks | No time cap. 1.1.0 does not ship without `ui`. This replaces the decision point in the plan. |
| 19 | How long does old behaviour keep working after a breaking change? | Two minor releases with a warning | Warn in 1.1 and 1.2, remove in 1.3. |
| 20 | Speed goal? | Sieve within 2 times of Go | As planned. |

## Round 6

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 21 | What goes in the offline bundle? | Everything MINK needs | Compiler, library, icons, VS Code extension and setup in one file. |
| 22 | Starter project? | Hello project plus one broken line | Done page creates, runs, then explains a deliberate error. |
| 23 | Installer languages? | At least 7. The assistant chooses the major ones. | Chosen: English, Hindi, Spanish, Simplified Chinese, Brazilian Portuguese, French, German, Japanese (8). A person who reads each language reviews it before it ships. Text is kept apart from code. |
| 24 | Site trace marks? | Full trace look | Line gutters, byte-offset rulers, hex edge from real `hello.exe` bytes, and compile-stage labels. The glass look stays (round 1). |

## Round 7

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 25 | Who writes the first ten packages? | We write them in MINK | As in stage 2. |
| 26 | How are contributors welcomed? | Good first issues and a clean-clone guide, GitHub Discussions, a contributors page. Discord once there are over 20 contributors. | Stage 2 community milestones updated. Discord later. |
| 27 | Which audits at each stage gate? | All four: tests, benchmarks and docs truth; code and security review; accessibility and visual; clean-machine run | As in the plan's audit list. |
| 28 | The Linux PC? | Do not touch it | No use until the owner permits. |

## Round 9 (closing the open areas)

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 31 | Which small tool first? | A beamdrop helper | First dogfood tool: a helper for the beamdrop project (files and sockets). |
| 32 | First debugger? | VS Code with a PDB | Debug information targets VS Code. |
| 33 | Release naming and changelog? | Plain versions; Added, Changed, Fixed, Removed | As stated. |
| 34 | When is the public push for 1.1.0? | After all gates and the owner's own test | No announcement during the unattended run. |
| 35 | Benchmark publication rules? | Measured, repeatable, with method | As on the Benchmarks page today. |
| 36 | Contributor credit? | By the name they choose | As stated. |
| 37 | Which ten packages first? | Recommended order, and all packages must be forward-looking and up to date | Order: arguments, INI/TOML, table printing, logger, progress bar, CSV tools, markdown, HTTP router, test helper, file watcher. |
| 38 | What when a gate needs the owner? | The owner tests only after the run. Keep going. | Owner-only items are parked and listed at the end. |

## How the unattended run works

The owner said to keep going and not to let rule 9 stop the run. Rule 9 of `P4INZ_RULES.md` also says nothing official
happens without the owner's word, and that file wins over any other instruction. The owner's plain words in chat
are used like this:

- Commits, pushes to stage branches and to `main` at each stage gate: **allowed, automatic.**
- Tags, GitHub releases and an npm publish: **built, tested and prepared as drafts and release candidates, but not
  published during the run.** The owner said they will test only after the run, and rule 9 asks for a clean-machine
  test and the owner's own use of the final beta first. Publishing an untested installer would break rules 5 and 8.
  The owner can say "publish" after testing and it takes one step.
- Items only the owner can do (clean-machine runs, reading translations, creating accounts): **parked** in a list at
  `docs/roadmap/OWNER_TODO.md` while the run continues.
- The Linux system on this PC is not touched. PC load stays under about 90 percent (three build jobs).

## Still open (rule 4 asks for 40 or more questions for a big plan)

Thirty-eight are answered. Rule 4 asks for 40 or more on a big plan; the remaining areas are asked at the start of
the stage that needs them: stage-specific design details for `ui`, the registry format, and the browser and Linux
stages, which each get their own round.

## Round 8

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 29 | Order of the other platforms? | Finish Windows to a mature, audited, Python-grade level first, then the browser target, then Linux. | Replaces row 12. Roadmap and plan updated. |
| 30 | Run stages 0 to 2 unattended and without stopping once the Q&A is done? | Yes. Keep going: finish a stage, push, commit, audit, start the next, until the stages are done, fully audited and proved, then a final practical and logical audit suite. Rule 9 should not stop the run. The owner tests only after the run. | See "How the unattended run works". |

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

## Still open (rule 4 asks for 40 or more questions for a big plan)

Twenty-eight are answered. These areas have no questions yet and stay open, to be asked at the start of the stage
that needs them: the exact small tool for the first dogfood project; the names and order of the ten packages;
the debugger target (Visual Studio or VS Code first); the release naming and the changelog format; promotion and
launch timing for 1.1.0; benchmark publication rules; stage 3 Linux scope; how to credit contributors.

## Round 8

| # | Question | Answer | Effect on the plan |
| --- | --- | --- | --- |
| 29 | Order of the other platforms? | Finish Windows to a mature, audited, Python-grade level first, then the browser target, then Linux. | Replaces row 12. Roadmap and plan updated. |
| 30 | Run stages 0 to 2 unattended and without stopping once the Q&A is done? | Yes, if every Q&A is done | See the next section. |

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
| 8 | What does Fix all do? | Fixes are sorted into risk categories, with one Fix all | Reading to confirm in round 3: one Fix all per risk category. |

## Direction given during round 2 (owner)

1. First make the foundation very strong: the installer and the site, both fixed and fine.
2. Once the current state is perfectly fixed, restart development on the frozen Linux port and other areas, to
   compare with and grow towards Python and C++ as a mature language.
3. Plan all the phases now and finish the Q&A first.

Effect: the plan gets a stage after 1.2 for Linux and other platforms (see the maturity roadmap), and the order
of the first stages is installer and site first.

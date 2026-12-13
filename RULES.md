# Working rules for MINK

These rules apply to everyone who changes this repository, including AI assistants working for the owner.
They add the MINK-specific rules to [P4INZ_RULES.md](P4INZ_RULES.md), the p4inz-code standing rules, which win if
the two ever disagree. Do not edit `P4INZ_RULES.md`.

## Activity and pushing (owner's rule, 2026-12-13)

P4inz wants MINK, and the other P4inz projects, to show the highest real contribution and activity on GitHub.
So:

1. **Every milestone is pushed, small or big, until the owner says to stop.** A milestone is a finished,
   tested piece: a fix, a test, a doc, a feature step. Commit it with a clear message and push it the same day.
   Do not hold finished work back to push it in one batch.
2. **Each stage ends on `main`.** Work goes on a stage branch (`next-1.0.7`, `next-1.1.0`, ...) and is pushed there
   at every milestone. When a stage's gate is true, fast-forward `main` to it and push.
3. **Activity must be real.** No empty commits, no padding, no fake issues or pull requests. The score is meant to
   show the work, so the work has to be there. Prefer many small, honest commits over one large one.
4. **Releases are separate from pushing.** Rule 9 of `P4INZ_RULES.md` says a push to `main` needs the owner's word.
   The owner gave it on 2026-12-13 for milestone pushes and for stage-end merges to `main`, until told to stop.
   Cutting a release, a version tag, publishing to npm or announcing anything still needs the owner's say-so
   each time.

## Safety rules learned the hard way

- Kill processes only by name and PID, never by command line alone.
- A command that rewrites files (`mink fmt`) must be given explicit paths. After a full test run, check
  `git status` for files nobody meant to change.
- Keep the PC load under about 90 percent: `tools/dev_guard.ps1 -Jobs 3`. Release builds of the compiler crash
  `rustc` on the owner's PC; use a debug build or retry.
- Do not use the installer's Install button in previews. It performs a real install.

## Product rules

- Windows 10 and newer only. Linux is frozen.
- The files are not code-signed. Never promise or suggest a certificate. Say only that SmartScreen may ask to
  confirm.
- Installer look: black (`#000`), custom, no native or browser look, no white scrollbars, no theme switch, the
  MINK watermark.
- Website look: the MINK design system (Ink, White, Fold, Edge, Paper), black and white with grey metal and
  glass on surfaces only, no gradients on the logo, no gradient text, no emoji.
- Everything user-visible is plain, checked against real files, and makes no speed claim beyond the measured
  benchmarks. Write it the way a person would; the `humanizer` rules apply.

## Quality rules

- Every change has a test that fails without it. Every stage ends with the full test suite, an audit and an
  update of the changelog, the known-limitations list and the website, so they say the same thing.
- A stage that misses its gate is not released and not renamed to fit.

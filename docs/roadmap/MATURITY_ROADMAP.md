# Roadmap to a mature MINK

Written 2026-12-13. This joins the installer plan, the 1.1.0 plan, the positioning paper and the known-limitations
list into one path. Dates are my estimates for one maintainer working steadily, not promises. Each stage ends
on a gate that is a fact you can check, not a date.

## What "like Python" means, and what it does not

Python is not only a language. It is 30 years of use, a huge library ecosystem (PyPI), every operating system,
a garbage collector, thousands of tutorials, and answers to almost every question already on the web. A new
language does not get all of that by shipping features. It gets it by being stable for years while people build
on it.

So the honest target for MINK is narrower and reachable:

> The language people on Windows reach for when they want a small, fast, dependency-free tool, and can trust
> it will still compile their program in five years.

That is a mature language in the sense that matters: stable, documented, debuggable, with libraries to build
on. It will not be "Python for everything". Windows 10 and newer only stays a limit.

## Where MINK is today (1.0.5)

Works: compiler, 27 standard modules, formatter, language server, VS Code extension, installer, twelve working
apps, benchmarks, hosted docs and site.
Missing: a real app UI (no callbacks), a package registry, debug information, modules with real names and
`pub`, easy memory (you free everything), array speed, a Marketplace extension, winget.

## The stages

| Stage | Name | Gate (all must be true) | Estimate |
| --- | --- | --- | --- |
| 0 | **1.0.6/1.0.7: fixes and installer A** | Bug fixes from the test apps released. Installer Doctor, Maintenance, support report, silent switches, tested on clean Windows 10 and 11. | 3 to 5 weeks |
| 1 | **1.1.0: "you can ship an app"** | The gates in [V1_1_0_PLAN](V1_1_0_PLAN.md): callbacks and `ui`, less manual memory, faster arrays, real modules, `mink doc`, debug info, first registry, winget, three flagship demos, the MINK-written setup window. | 4 to 6 months after stage 0 (the cut line, with callbacks, `ui`, memory, arrays and docs, about 3 months) |
| 2 | **1.2: "tools people build with"** | Ten useful packages installable by name. A tool library (command line, INI/TOML, dates, registry, services, clipboard, notifications). Installer B: versions, update check, starter project, offline bundle. A profiler or at least timing output. Five outside people have shipped something. | 3 to 4 months |
| 3 | **1.3: "daily driver"** | Real stability: a compatibility promise for source code, a test suite of at least 50 programs from outside contributors, `mink lsp` with code actions and workspace search, a debugger session that steps through MINK source, installer C (accessibility, languages, winget live). | 3 to 4 months |
| 4 | **2.0: "mature"** | The language is frozen under a written stability policy (what may change, how long an old form keeps working). Two years of 1.x with no silent breaking change. An ecosystem that does not depend on the maintainer: outside maintainers on the compiler and library, a governance process that has been used. A book. | About 18 to 24 months from now |

Added together, "usable for real work on Windows" is **1.1.0, roughly mid to late 2027**. "Comfortable daily
driver" is **1.3, roughly the end of 2027 or early 2028**. "Mature" is **2.0, about two years out**, and it is
mostly gated by time in use and by other people, not by code.

## What speeds this up, and what slows it down

Speeds up:
- Keeping the scope on the cut line and moving everything else to the next stage.
- The twelve test apps as the regression suite: every compiler change is checked by real programs.
- Outside contributors on the library and docs. The contributor guide has to work first.
- A second build machine or retries for release builds (the owner's PC crashes `rustc` on release builds).

Slows down:
- One maintainer. Every stage above is a few months of full-time work for one person.
- Changing ownership and modules (stage 1) can break old programs. The compatibility mode and the test apps
  are the protection, and they cost time.
- Callbacks (stage 1) are the single biggest unknown. If they take more than a few days, `ui` moves to 1.2.

## The first month, in order

1. Branch `next-1.0.7`. Installer Doctor with a test per check. Maintenance page. Remove report.
2. Support report and the silent switches, documented, with the exit codes.
3. Release 1.0.6 with the test-app bug fixes (releases need retries on this PC).
4. Branch `next-1.1.0`. Callbacks C1 (a thunk pool), with its six tests. Go or no-go on `ui` for 1.1.0.
5. Memory ergonomics (`&Str` for library calls, path-sensitive ownership) measured on the twelve apps.

## How we will know it is working

- Each stage's gate is checked and written in the changelog before the next stage starts.
- The website numbers (benchmarks, sizes) are re-measured at every release and never promised in advance.
- A stage that misses its gate is not released. It is not renamed to fit.

## After Windows is mature: the order of the other platforms (owner decision, 2026-12-13)

1. **Windows first, until it is mature at an audited, Python-grade level.** That means the stage 4 (2.0) gate above,
   checked by a full audit, not just the code being finished.
2. **Then the browser target** (WebAssembly, and possibly JavaScript). A second code generator and a smaller
   browser runtime; an in-browser playground comes with it.
3. **Then Linux x86-64**, reviving [the Linux plan](LINUX_X86_64_IMPLEMENTATION_PLAN.md).
4. macOS and a garbage collector stay unscheduled. Code signing stays dropped.

This moves Linux from "stage 3" in the stage plan to after the browser target. Each of these is a new stage, with its own
Q&A round first. The Linux system on the owner's PC is not used until the owner permits it.

## What is not on this road

macOS, a garbage collector and code signing. Any of these can be reopened by the owner. Each would be a new stage,
not a patch.

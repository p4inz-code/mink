# Plan: a fully custom MINK installer

Written 2026-12-03. Status: plan only, nothing built from it yet.

## What the references show

I read the owner's other repositories on GitHub (`p4inz-code`).

- **kinoz** has the real installer source. `packaging/installer.iss` is a thin Inno Setup wrapper that never
  shows an Inno wizard: it unpacks a payload with `tar.exe` and starts `kinoz.exe --installer`. The window is
  drawn by the app itself (`src/installer/Installer.cpp`, Qt) with these pages: Choose, Maintenance, Doctor,
  Remove, Working, Done, Failed. It writes only to the current user's registry, checks every file against a
  SHA-256 manifest, and keeps a log in the temp folder.
- **outlinedesk** has no installer source (the repository holds docs, the website and releases only). What it
  gives us is the product side: a per-user setup with no administrator rights, a default folder the user can
  change, a plain unsigned-file note with the hash check, uninstall from Windows Settings > Apps, and a person
  who answers install problems.

## Where MINK stands

MINK already follows the Kinoz design: the Inno wrapper, a payload with a manifest, per-user install, rollback,
a log, uninstall from Apps and features (`docs/implementation/INSTALLER.md`). The icons are in place: the
`mink.exe` and `mink-Setup-1.0.5.exe` we ship both carry the MINK icon, and `.mink` files register their own icon.

The one gap against the owner's rules (custom, black, no native or Chrome look) is the window itself. Ours is an
HTML page in an Edge `--app` window, so the title bar and its buttons belong to Edge. Kinoz does not have this
problem because Qt draws everything.

## Why it is not a small change

A window with no borrowed title bar needs a Win32 window and a message loop. Two things block that today:

1. The compiler crate forbids `unsafe` code and has no dependencies, so the Rust installer cannot create a
   window itself.
2. MINK programs cannot yet hand Windows a callback, which a window procedure needs
   (`docs/roadmap/CALLBACKS_AND_UI_PLAN.md`).

## Options

| Option | Result | Cost | Problem |
| --- | --- | --- | --- |
| A. Keep the Edge window, polish it | Custom page, Edge title bar stays | Small | Does not meet the rule fully |
| B. A small separate setup program in another language with a frameless window | Fully custom | Medium | A second toolchain in the repo; breaks "MINK builds itself" |
| C. Write the setup window in MINK once callbacks and `ui` exist (1.1.0) | Fully custom, and the best proof of the language | Medium, after the 1.1.0 callback work | Waits for 1.1.0 |
| D. WebView2 | Frameless HTML window | Medium | Needs COM calls and the WebView2 runtime; same blocker as B |

## Recommendation

Do **C**, and do A now so nothing is blocked.

1. **Now (1.0.x), option A.** Keep the Edge window. Use the Kinoz page set and wording so the flow is the same
   as the reference: Choose, Maintenance (repair, change, remove), Doctor (checks with fixes), Remove, Working,
   Done, Failed, plus a copyable log path. Keep the black custom look and the rules in
   `feedback-installer-ui-rules`.
2. **1.1.0, option C.** When callbacks and the `ui` module land, rebuild the setup window as a MINK program with
   no title bar of Windows or Edge: its own close and minimise buttons, drag area, black surface with the white
   watermark logo. The Inno wrapper and the payload stay as they are. The Edge window remains as the fallback
   when the MINK window cannot start.
3. **Gate for 1.1.0.** The setup file starts a window with no browser involved, installs, repairs and removes on
   a clean Windows 10 and Windows 11 machine, and the existing installer tests pass against the new window.

## What I will not claim

No page or release note says the installer is fully custom until option C ships. Until then it is "a custom
setup window", which is true.

## Decisions (owner, 2026-12-03)

- The Edge window is acceptable as the interim. The fully custom window waits for 1.1.0 (option C).
- The installer should hold everything a user needs, with strong support. Research is in
  [INSTALLER_RESEARCH.md](INSTALLER_RESEARCH.md).
- **Doctor:** reports first, then fixes on a click per item. No change happens until the user presses a button.
- **Updates:** checked only when the user clicks "Check for updates". No background request.
- **Support:** both an email address and a prefilled GitHub issue. The report is shown to the user and copied;
  nothing is sent automatically. The report holds no user name or personal paths when it goes into a public issue.

## Scope of the first installer rebuild

1. Pages: Choose, Maintenance (repair, change, remove), Doctor, Versions, Update, Starter project, Working,
   Done, Failed, Remove with a report of what was deleted and what was kept.
2. Doctor checks: the Kinoz list plus the MINK checks in the research file.
3. Support report button, with the email and the prefilled issue link.
4. Every option as a documented switch with stable exit codes, for scripted and team installs.
5. An offline bundle: one setup file with everything inside, for PCs with no internet.
6. Keyboard-only use, screen-reader labels and a high-contrast check; more languages later.
7. A winget manifest after the next release has a stable URL and hash.

- **Support email:** atharva.patil.cg@gmail.com (given by the owner for the public installer and site).

## Still needed from the owner

- Which language to add first after English, if any.

## Order of work

1. Doctor and its fixes, with tests that break an install on purpose and check each fix.
2. Maintenance page (repair, change) and the remove report.
3. Support report and silent switches documented.
4. Versions, update check, starter project.
5. Offline bundle, then accessibility pass, then the winget manifest.
6. 1.1.0: the MINK-written window replaces the Edge window (option C).

## Audit of this plan (2026-12-03)

What is strong: it reuses the existing engine (staging, rollback, manifest, host trait), copies a design that
already works in Kinoz, keeps every change behind a click, and sends nothing without the user seeing it.

Weak spots found, and the fix for each:

| Weak spot | Fix |
| --- | --- |
| The installer is Rust with no dependencies, so it cannot make an HTTPS request for the update check | Ask PowerShell through `host.rs` (`Invoke-RestMethod` to the GitHub releases API). Tests use the fake host. |
| An update that downloads and runs a file is an attack surface | Download the setup file and its `.sha256`, compare, and only then start it. Refuse on mismatch. Show the hash to the user. |
| The support report could leak a user name or personal paths into a public issue | Replace the user profile path with `%USERPROFILE%` and the user name with `<user>` before showing it. The user can read and edit the text first. |
| Too much for one release; the list could block 1.0.6 | Cut line below. |
| "Fix" buttons could damage a working install | Every fix goes through the same staging and rollback as install. A fix that fails leaves the files as they were. |
| No pass or fail definition | Acceptance tests below. |
| Offline bundle makes the setup file bigger | The payload is about 4 MB today, so this costs little. Measure before promising a size on the site. |
| Versions page depends on `mink use` being solid | Add tests for switching and removing the active version before building the page. |

**Cut line.** Release A: Doctor, Maintenance (repair, change, remove report), support report, silent switches
documented. Release B: Versions, update check, starter project, offline bundle. Release C: accessibility pass,
second language, winget. The MINK-written window (option C) lands with 1.1.0 regardless.

**Acceptance tests.**
1. For each Doctor check, break the install in exactly that way on a temp copy and assert the check fails, the
   fix repairs it, and the check then passes.
2. A fix that fails midway leaves the install unchanged.
3. Silent install, repair and remove return the documented exit codes and change nothing outside the install
   folder and `HKCU`.
4. The support report contains no user name and no profile path.
5. Update check: a wrong hash is refused, a right hash proceeds (fake host).
6. Keyboard-only run through every page; every control has an accessible name.
7. A clean Windows 10 and Windows 11 run of install, change, repair, remove, checked by hand by the owner.

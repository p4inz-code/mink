# Installer research

Written 2026-12-03. Input for [CUSTOM_INSTALLER_PLAN.md](CUSTOM_INSTALLER_PLAN.md). Sources: the owner's
Kinoz repository (read directly), Outlinedesk's download page, and public documentation for rustup, VS Code,
winget and the Node.js installer (web search; items I could not confirm are marked).

## What other installers do

| Product | What it does that MINK can learn from |
| --- | --- |
| **rustup** | One command line for every choice: `--no-modify-path`, `--default-toolchain none`, `--profile minimal`. `rustup self uninstall` reverts the PATH change. Several toolchains side by side. MINK's `mink use` and `mink versions` are the same idea. |
| **VS Code (user setup)** | Installs per user, no admin rights, into `%LOCALAPPDATA%\Programs`. Optional boxes (context menu, file associations, add to PATH), all off or on by plain choice, plus silent flags (`/VERYSILENT /MERGETASKS=...`). Lesson: every GUI choice needs a command-line twin so teams can script it. |
| **winget** | Understands Inno, portable and zip packages and sets the silent switches itself for Inno. Our setup file is Inno-built, so a manifest is a small job once there is a release URL and hash. I did not confirm the submission checklist; check the winget-pkgs authoring guide before submitting. |
| **Node.js (MSI)** | Offers an optional "tools for native modules" step. The community often struggles with it, which is a warning: an installer that downloads a lot of other software hides failures. I found no official description of its repair and change flows. |
| **Kinoz (owner's repo)** | The model to copy: pages Choose, Maintenance, Doctor, Remove, Working, Done, Failed. The Doctor checks the install folder, every file against a SHA-256 manifest, the Start Menu shortcut, the Settings > Apps entry, the right-click menu, the Open with list, whether the data folder is writable, damaged settings files, and free disk space, and offers a one-click fix for each. It logs to the temp folder. |
| **Outlinedesk (owner's repo)** | Product wording and support: per-user, no admin, changeable folder, plain unsigned-file note with hash check, uninstall from Apps, a person answers install problems by email. No installer source in that repo. |

## What MINK has today

Per-user install to `%LOCALAPPDATA%\Programs\MINK`, staged files with rollback, a payload manifest with SHA-256
checks, PATH, file association, VS Code extension, Apps and features entry, `mink versions` / `mink use`, silent
and terminal modes, a log, and a window served to Edge in app mode.

## Gaps against the owner's goal ("the user gets everything in there, and top support")

1. No Doctor page and no repair or change page (Kinoz has both).
2. No update check; the setup file cannot tell you a newer version exists.
3. No first-run step: nothing creates a project or runs a first program.
4. No support path inside the installer: a failed setup shows an error but no one-click way to send a report.
5. Window is Edge's, with Edge's title bar (see the custom installer plan).
6. Choices have no complete command-line twin documented in one place.
7. No winget package.

## Features to put in the plan

- **Doctor:** every Kinoz check, plus MINK's own: `mink.exe` runs and reports its version, PATH has the right folder
  once (and no second, older MINK earlier in PATH), `.mink` association and icon, VS Code extension installed
  and matching the compiler, `stdlib` present and matching the manifest, other MINK installs found on the PC,
  write access to the temp folder, disk space, and a note when SmartScreen blocked the file.
- **Repair and change:** repair files from the payload, change options without reinstalling (PATH, association,
  context menu, VS Code, shortcuts), remove.
- **Versions:** list, install, switch default and remove versions from the window.
- **Update check:** read the GitHub releases feed on request (never silently), show notes, update in place.
- **Starter project:** create `hello`, build and run it, open it in VS Code, show the exit code and a first
  error with `mink explain`.
- **Support:** a "Copy support report" button that gathers the log, versions, Windows build and Doctor results
  into text the user can read before sending; a link to open a GitHub issue prefilled with it, and the support
  email. Nothing is sent automatically.
- **Silent mode:** every option as a switch, documented, with stable exit codes.

## Not found, to check later

winget-pkgs submission checklist; Node.js installer repair flow; how SmartScreen scores a new unsigned Inno
wrapper (only the owner's real downloads will tell).

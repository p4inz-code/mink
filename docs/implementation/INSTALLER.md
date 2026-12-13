# The MINK installer

This is how the Windows setup file works, why it is built this way, and how it is tested. For what a user
sees, read [`docs/language/WINDOWS_INSTALLATION.md`](../language/WINDOWS_INSTALLATION.md).

## What gets built

`tools/build_installer.ps1 -Exe <mink.exe>` writes, under `dist\`:

| File | What it is |
| --- | --- |
| `payload\` | `bin\mink.exe`, `stdlib\`, `windows\`, `LICENSE` and `payload-manifest.txt` |
| `payload.zip` | the payload, for the setup wrapper |
| `mink-<version>-portable.zip` | the same files plus a short `README.txt`, with no manifest |
| `installer\mink-Setup-<version>.exe` | the setup program |
| `*.sha256` | the SHA-256 of each of the three files above |

`mink.exe` gets its icon and version information in this step, from a copy of the compiler running
`mink resource`. The setup file is not code-signed, so Windows SmartScreen may ask you to confirm it.
Signing will be added later.

## How it runs

`mink-Setup-<version>.exe` is a thin Inno Setup wrapper, built like the Kinoz setup file. It never shows an
Inno wizard. It unpacks the payload into a temporary folder with the `tar.exe` that ships with Windows and
starts `mink.exe installer` from there. Everything else is MINK's own code in `src/installer/`:

| Part | Where | What it does |
| --- | --- | --- |
| Command line | `installer/mod.rs` | the switches, silent runs, the terminal fallback, removal from a temporary copy |
| Install steps | `installer/flow.rs` | the order of an install and of a removal |
| File work | `installer/engine.rs` | the layout, staging, rollback, the launcher, versions |
| Payload check | `installer/manifest.rs` | the manifest and SHA-256 verification |
| Machine work | `installer/host.rs` | PowerShell scripts, Apps & features, elevation check (behind a trait, so tests use a fake) |
| The window | `installer/server.rs` and `assets/installer/` | a local page, shown in an Edge app window |
| Versions | `versions.rs` | the launcher's dispatch, `mink versions`, `mink use` |

The compiler crate forbids `unsafe` code and has no dependencies, and the installer keeps to both. The registry
is changed through `reg.exe` and the existing registration scripts, not through Windows API calls.

## The window

The window is an HTML page served on `127.0.0.1` and opened in Microsoft Edge's `--app` mode, which has no tabs or
address bar. That gives a fully custom look with the MINK artwork, with nothing to install and no GUI library in
the compiler. If Edge cannot be found, setup carries on with questions in the terminal.

Because a local server is a door, it is kept narrow:

- it listens on the loopback address only, on a random port;
- every request must carry the exact `Host` it expects, which defeats DNS rebinding;
- every `/api/` call needs a random token that only the page it served knows;
- the page's Content-Security-Policy allows only its own scripts and styles;
- request bodies are capped at 64 KB, and the choices it accepts are checked (a relative folder, `..`, or an
  editor the installer did not find are refused);
- the window sends a heartbeat. If it goes quiet, setup treats the window as closed and exits with code 8.

## Where things go

```
%LOCALAPPDATA%\Programs\MINK\
  bin\mink.exe             the launcher (a copy of the newest mink.exe); this folder is on the PATH
  windows\                 the file-type kit, shared by every version, so the icon path never changes
  versions\<version>\      bin\, stdlib\, LICENSE and the manifest, one folder per version
  default-version.txt      the version the launcher runs
  mink-install.json        what setup did, so removal can follow it
```

The launcher decides which version to run: the `MINK_VERSION` variable, then a `.mink-version` file in the current
folder or above, then the default. `mink versions` lists them and `mink use <version>` changes the default.

## Safety rules

- **Per user.** Nothing is written outside the profile except the per-user registry. An administrator run is
  refused (exit code 3) unless asked for, because MINK would be installed for that account only.
- **Nothing of yours is touched.** A folder that already holds other files is refused (exit code 6). Removal only deletes
  the paths in the layout above, and leaves the folder if anything else is in it.
- **Verified first.** Every payload file is checked against the manifest before anything is copied. A mismatch stops
  setup with exit code 7 and writes nothing.
- **All or nothing.** A version is staged in `versions\<version>.new` and renamed into place, the kit and the launcher
  the same way, and a failure restores what was there.
- **Launcher swap.** Windows will not overwrite a running program but will rename it, so the old launcher is moved
  aside and the new one renamed in. Terminals that are already open keep working.
- **Removal runs from a copy.** The program that removes MINK would be deleting itself, so `mink installer --uninstall`
  copies itself to `%TEMP%`, exits, and the copy does the work. The install record is removed before the launcher, so
  a silent removal can report success once the record is gone.
- **PATH.** The installer only removes a PATH entry it added itself.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | done |
| 1 | failed |
| 2 | the switches were not understood |
| 3 | running as an administrator |
| 4 | a file is in use (MINK is running) |
| 6 | the folder is not allowed |
| 7 | the installer files are damaged |
| 8 | cancelled, or the window was closed |

A silent run through `mink-Setup-<version>.exe` ends with 0 when it worked. When it does not, the setup file's
own failure code applies, because Inno cannot return the inner program's code.

## How it is tested

- **Unit tests** (`src/installer/`, `src/versions.rs`): the engine and the flow against a temporary folder and a
  fake machine (fresh install, reinstall, upgrade, rollback, refusals, removal, PATH ownership); the manifest; the
  JSON; and the window's server against real local connections (token, host, headers, install, failure, removal,
  idle, hostile input).
- **The validator** (`validation/windows_filetype/verify_filetype_association.ps1`, step 6f): the real compiler
  installs, upgrades and removes MINK in a temporary folder, checks the registry and Apps & features through
  Windows, refuses a folder with other files and a damaged payload, and the machine is restored afterwards.
- **By hand, in a browser:** the install and removal pages were walked through in the built-in browser against the real
  server, and a silent run of the real `mink-Setup-<version>.exe` installed and removed MINK in a scratch folder.

## Doctor, repair, change and support (1.0.7)

The setup window and the command line can look after an install that is already there.

### The Doctor

`src/installer/doctor.rs` reads the install folder and asks the machine (through the `Host` trait) and reports
fourteen checks in four groups. It changes nothing. Every state is written as a word: OK, Warning or Problem.

| Group | Checks |
| --- | --- |
| Files | the install record; every version's files against the manifest that was installed with it; the default version; the launcher is a copy of the default version |
| Windows | MINK's folder on your PATH (missing or listed twice); another MINK on the PATH (earlier or later than this one); the .mink file type and its icon; the Apps & features entry |
| Other | another MINK copy that runs first; the launcher runs and prints its version; the install and temporary folders can be written; free disk space |

### Fixes

`src/installer/fixes.rs` holds one fix per kind of problem. Each fix sits in one of three risk groups and is shown
with that word on its button.

| Risk | What it may touch | Fixes |
| --- | --- | --- |
| Safe | MINK's own files and entries | write the install record again, copy the launcher again, reset the default version, register the .mink file type, list MINK in Apps & features, restore files from the setup files |
| Careful | something shared | add MINK to the user PATH, move MINK first on the user PATH (`mink-path.ps1 -Add -Front`) |
| Risky | deletes something | delete another copy's `mink.exe` that comes first on the PATH |

After every fix the same check is run again and the page shows the new state, so a fix that did not work is not
reported as done. A fix that fails says why and changes nothing it had not already finished. Deleting another
copy is refused unless the file is named `mink.exe`, sits in a folder that is on the PATH today, and is not inside
this install. Restoring files needs the setup files; without them the button says so.

### Change and repair

`change_choices` changes the file type extras, the editor and the PATH without reinstalling. When a file-type
option changes, the registration is removed and written again with the new choices, so nothing stale is left.
Reinstalling the same version from the setup files is the repair for damaged program files.

### Remove report

A removal ends with a list of what was deleted (versions with file counts and sizes, the launcher, the kit, the
file type, the PATH entry if Setup added it, the Apps & features entry) and what was left alone (a PATH entry
Setup did not add, any file in the folder that Setup did not make, your own programs).

### Support report

The Help window builds a report: setup version, Windows version, install folder, the Doctor's results and the
last lines of the setup log. The user name, computer name and profile folder are replaced before it is shown
(`<user>`, `<computer>`, `%USERPROFILE%`). The person can copy it, open a prefilled GitHub issue, or write to
the support email, which is shown as plain text. Nothing is sent by Setup.

### Command line

```text
mink installer --doctor [--root <folder>]
mink installer --doctor --fix safe [--fix careful] [--payload <folder>]
mink installer --change --no-path --no-context-menu [--root <folder>]
```

`--doctor` and `--fix` end with exit code 0 when everything is fine, 9 when warnings remain and 10 when problems
remain. `--change` ends with 0 when it worked and 1 when it failed. The other exit codes are listed at the top of
`src/installer/mod.rs`: 0 done, 1 failed, 2 bad arguments, 3 running as administrator, 4 MINK is in use, 6 folder
not allowed, 7 damaged installer files, 8 cancelled.

### What is tested

Every check has a test that breaks an install in exactly that way. Every fix has a test that breaks, fixes and
looks again, a test that a failing fix leaves things as they were, and the deletion fix has tests for each refusal.
The window's API, the report and the command line are tested through the real local server and `run()` with a
host that remembers what the fixes do to it. The real `mink-path.ps1` is run by `tests/installer_path_script.rs` against a throwaway registry key (never
the real PATH). The file-type script is not run by the tests; it is covered by a clean-machine run (see
`docs/roadmap/OWNER_TODO.md`).

## Languages (1.1.0)

The window can show English, Hindi, Spanish, Simplified Chinese, Brazilian Portuguese, French, German and Japanese.

- Every sentence is written once, in English, inside `assets/installer/installer.js`, through the function `t('...')`. A sentence with a gap uses `{0}`, `{1}`, `{2}`.
- Each other language is one file, `assets/installer/lang/<code>.json`, that maps the English sentence to its translation. A missing entry shows the English sentence.
- The window picks the language from the PC (the browser language list) and remembers a choice made in the **Language** button.
- A test reads every sentence out of the script and checks that all seven files have it, that none is empty, and that each keeps the same `{0}` slots.
- Every translation is shown as "Not yet read by a person" until the owner has a person who reads that language review it. After that, change its flag in `LANGUAGES` in the script.
- Doctor check titles, fix labels and progress lines are produced by the program in English and are not translated yet.
- The bundled Latin fonts have no Devanagari, Chinese or Japanese letters, so those languages use the fonts Windows already has.

## Accessibility check (1.1)

Measured on the running page for the Welcome, License, Location, Options, Maintenance, Versions, Update and About screens
(a script in the browser, not a screenshot): every button, link and checkbox has a name; every text and control colour
has at least 4.5:1 contrast on its background; every button is at least 24 pixels high (inline links in a sentence are
22 pixels, which WCAG 2.2 allows); the page language is set and follows the chosen installer language; the side panel,
the page and the footer are landmarks; the step list marks the current step; an open sheet makes the page behind it
inert and Esc closes it; every control has a visible focus ring (`:focus-visible`); the progress bar is a
`progressbar` with a value; motion stops under `prefers-reduced-motion`. The text box on the Location screen is named by
its `<label for>`.

Not covered: a real screen reader run (NVDA or Narrator), and high-contrast mode. Both need a person; they are listed in
`docs/roadmap/OWNER_TODO.md`.

High contrast: under `forced-colors` the check marks, radio dots, progress bar, current step and focus ring use system colours. Checked by rendering the controls in headless Edge with `--force-high-contrast`; not yet checked with a screen reader or on a second PC.

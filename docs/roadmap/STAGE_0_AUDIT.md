# Stage 0 audit

Run 2026-12-13 on branch `next-1.0.7`, before it was merged to `main`. It says what was checked and what was not.

## Checked

| Check | Result |
| --- | --- |
| Full `cargo test --no-fail-fast` with `NoDefaultCurrentDirectoryInExePath` unset (known machine issue T2) | 111 suites, 3,915 tests, 0 failed |
| Same run with the variable set | `process_lib` fails 8 tests (known T2: the tests start programs by name from the current folder). Not a MINK fault. |
| `git status` after the run | Nothing changed except line endings in `P4INZ_RULES.md` (not edited) |
| Installer tests | 73 tests in `src/installer/tests.rs`: every Doctor check, every fix with a look-again, the refusals of the delete fix, the API through a real local server, the support report redaction, the command line exit codes, the remove report against a directory walk |
| Real PATH script | `tests/installer_path_script.rs` runs the real `mink-path.ps1` (add, move first, remove) against a throwaway registry key |
| Doctor page, Fix all, Remove report page | Opened in the browser pane against a throwaway install; one Fix all run end to end |
| Website | All internal links and heading anchors resolve on 22 pages; no unfilled `{{token}}`; the home page checked after the redesign |
| Friction log | No open entry of type bug |
| Docs truth | Changelog, known limitations, installation guide, installer doc and README say the same about the installer and signing |

## Read, not run through a tool

I read the diff of `src/installer/` for the risks below. This is not the `/code-review` skill, which the owner
can run on the branch.

- The delete fix cannot delete anything but a file named `mink.exe`, in a folder that is on the PATH now, outside
  the install. Tested.
- Every new API call needs the token and the right Host header like the old ones. Tested for the new calls.
- The page builds all text with `textContent`, never `innerHTML`.
- The support report is redacted on the server, so the page never holds the raw identity.
- `change_choices` and the fixes write only inside the install folder and under HKCU.

## Not checked

- **Clean-machine runs** of install, change, repair and remove on Windows 10 and 11 (the owner's college PC). The
  registry and the file-type script are not run by the tests (see `OWNER_TODO.md`).
- **Installer languages** (milestone 0.12). The text is not yet separated from the code, and no translation has
  been reviewed. Not started.
- **Accessibility audit** of the setup window and the new site pieces beyond reading the markup: no screen reader
  or contrast tool was run.
- **Benchmarks** were not re-run. No compiler or runtime code changed in this stage.
- **The Windows Sandbox run** the plan mentions.
- **Mobile and tablet widths** of the redesigned home page.

## Known gaps in what was built

- The Doctor does not yet check the VS Code extension (the "Editor" group is empty). The plan lists it; the
  check needs a way to ask VS Code about installed extensions that was not built.
- Messages from the Doctor and the fixes are English only, even when the window is later translated; a
  translation pass has to give them keys.
- The Doctor page cannot yet reopen itself from the setup program's Done page.

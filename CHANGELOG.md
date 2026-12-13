# Changelog

All notable changes to MINK. The newest release is first.

## 1.1.0 (next)

### Added
- The setup window stays usable in Windows high-contrast mode, and the prepared winget manifest now carries the hash of the published setup file (the earlier one did not, so a winget install would have failed).
- **`pub` now means something.** In a module that marks any declaration `pub`, naming an unmarked one as `module::name` or in `use` is an error. Modules with no `pub` behave as before. Unqualified names are still shared by all modules.
- Fixed: a `mod ui` window ended with E-R05 if a key was pressed before anything had been clicked. Found by flooding the example windows with messages.
- **Debugging.** `mink build --debug` writes a `.pdb`, so Visual Studio, VS Code (C/C++ extension) and WinDbg can stop on lines of MINK source, step through them and show the call stack. Variables are not recorded yet. See `docs/toolchain/DEBUGGING.md`.
- The course is translated into Chinese, Spanish, French, German, Japanese and Portuguese (not yet checked by native speakers). `docs/ai/MINK_FOR_AGENTS.md` is one file to give a coding agent: the rules, tested programs and every function signature.
- A course on the website, `docs/learn`, eight chapters from a first program to threads, a web server and Windows calls. The test suite runs every program in it.
- Website rebuilt: a home page modelled on nodejs.org, a release centre generated from the published releases, a report form that fills in the GitHub issue forms, a support page, and seven languages. It is built and checked on every push to main.
- **Callbacks.** `rt_callback(function, argument_count)` hands Windows a function address that calls your MINK
  function, and `rt_callback_free(address)` gives the slot back. Up to 16 at once, up to four integer arguments.
  This is what window procedures, timers and `EnumWindows` need. A slot left claimed at exit is reported as a
  leak (E-R06). See `docs/language/CALLBACKS.md`.
- **A window toolkit, `mod ui`.** A window with no Windows title bar or controls: MINK draws the title bar, the
  labels and the buttons itself with GDI (black, hairlines, one accent colour), handles hover, press and click,
  and lets the window be dragged by its title bar. `ui_window`, `ui_label`, `ui_button`, `ui_set_text`, `ui_run`
  and `ui_free`, plus check boxes, a progress bar, a one-line text box, a timer and a list. The examples are
  `examples/ui_counter` and `examples/ui_form`. Text selection is next. See the
  standard library reference, section 27.

- **`mod cli`: command-line arguments.** `cli_has("--verbose")`, `cli_option("--out", "default.txt")` for
  `--out value` and `--out=value`, `cli_positional(n)` and the counts. Example: `examples/cli_args`.
- **`mod ini`: settings files.** `ini_get`, `ini_has`, `ini_get_int` and `ini_set` read and edit `key = value` files with
  `[sections]` and comments, keeping the rest of the text as it was. Example: `examples/ini_config`.
- **`mod html`: HTML pages.** `html_escape`, `html_attr`, `html_el`, `html_el_attr`, `html_text_el`, `html_replace`
  (a `{{key}}` template) and `html_page`. Example: `examples/html_page`.
- **`mod winreg`: the Windows registry.** `reg_get_str`, `reg_get_int`, `reg_set_str`, `reg_set_int`,
  `reg_delete_value` and `reg_delete_key` under `HKEY_CURRENT_USER` or `HKEY_LOCAL_MACHINE`. Example:
  `examples/registry`.
- **`mink doc`.** Writes plain HTML pages from the `///` comments above declarations, with signatures and no scripts;
  `--check` fails when a public function has no comment. See `docs/toolchain/DOC_COMMAND.md`.
- **Local time.** `time_zone_offset()` (seconds ahead of UTC, daylight saving included) and `time_local(ts)` in
  `mod time`. Example: `examples/time_zone`.

- **Tray icons, popup menus and notices in `ui`.** `ui_tray`, `ui_tray_tip`, `ui_tray_remove`, `ui_notify`, `ui_hide`,
  `ui_show`, `ui_close`, `ui_start_hidden`, and `ui_popup` / `ui_popup_at_cursor` for a menu that MINK draws itself.
  Examples: `examples/ui_tray` and `examples/clip_history` (a clipboard-history tool that lives in the tray).
- **`mod clip`: the clipboard.** Unicode text in and out: `clip_get`, `clip_set`, `clip_clear`, `clip_has_text`,
  `clip_formats`.
- **Packages by name.** `mink pack` makes a `.minkpkg` file and prints its SHA-256, `mink search` reads a registry index,
  and `mink add <name>` downloads a package, checks its hash before unpacking, and declares it. See
  `docs/toolchain/REGISTRY.md` and `docs/security/NETWORK_FETCH_THREAT_MODEL.md`.
- **`mink new <name>`** makes a project that runs; **`mink run --time`** prints compile and run times on stderr.
- **Language server:** workspace symbol search and a "Format this file" code action.
- **Setup window:** eight languages (English, Hindi, Spanish, Simplified Chinese, Brazilian Portuguese, French,
  German, Japanese; the seven translations are marked "not yet read by a person"), a Versions page (list, make
  default, remove), and an update check that runs only when you click it and keeps a download only if its SHA-256
  matches. See `docs/implementation/INSTALLER.md`.
- A guided tour (`docs/language/TOUR.md`) whose examples the test suite runs, and the compatibility promise
  (`docs/language/COMPATIBILITY_PROMISE.md`).

### Fixed
- The byte helper in `mod winreg` returned wrong values for bytes of 128 and up, so registry text that is not plain
  ASCII could be misread.

### Changed
- **Faster memory access in single-threaded programs.** The runtime skips its spin lock until the program first starts a
  thread, a task or a callback, and `rt_mem_load` and `rt_mem_store` inside the block the runtime last checked are done
  inline, with no call. Anything else, and every access once a second thread exists, still goes through the runtime's checks.
  The benchmark sieve went from about 56 ms to about 27 ms on this PC (Go: 14.5 ms). The other three benchmarks do not
  use arrays and are unchanged; run `testapps/bench/run.py` for the full table.
- **Less manual memory for strings.** A function that only reads a string can take `&Str`, and the runtime intrinsics
  (`rt_str_len`, `rt_str_byte`, `rt_str_eq`, `rt_to_cstr` and the rest that read a string) accept the borrow
  directly. No copy, no `rt_str_free` in the helper. `rt_str_len(*s)` still works.
- **The ownership check follows each path through `if` and `match`.** A string that was freed and then given a new
  value in every branch is usable after the branches (before, it was reported as moved). One that is not given a
  value in every branch is still reported (E-S10).
- `rt_callback` now takes functions of different shapes in one program (each call is typed on its own).

## 1.0.7 (next)

There is no separate 1.0.6 release. Its fixes ship here, with the new installer tools and the new website.

### Added
- **Setup: the Doctor.** Run the setup file again on a PC that has MINK and choose "Change, repair or remove",
  then "Check this install". It checks 14 things in four groups (Files, Windows, Editor, Other), says what is
  fine and what is not in words, and offers a fix for each problem. Fixes are marked Safe, Careful or Risky,
  each group has its own Fix all, and nothing changes until you press a button. After each fix the check runs
  again so you can see it worked.
- **Setup: change options without reinstalling** (icon, right-click entries, New menu, preview, Default apps,
  PATH), and **reinstall from the setup files** to restore damaged program files.
- **Setup: remove report.** Removal ends with a list of what was deleted and what was left alone.
- **Setup: support report.** Help and support builds a report with your user name, computer name and profile
  folder left out. Copy it, open a prefilled GitHub issue, or write to the support email shown as text. Nothing
  is sent by Setup.
- **Command line:** `mink installer --doctor`, `--fix safe|careful|risky` and `--change` with the `--no-...`
  options. `--doctor` and `--fix` exit with 0 (fine), 9 (warnings remain) or 10 (problems remain).
- **Website:** hosted documentation with search (13 documents), a downloads page with checksums and every
  release, a compiler-trace look (line numbers on code, a strip of the first 192 bytes of a hello.exe built
  when the page was built), and the Windows installation guide now covers check, repair and remove.
- `mink-path.ps1 -Add -Front` puts a folder first on your PATH, once, keeping every other entry in order.
- Four examples: `json_config`, `web_loopback`, `winapi_info`, `hash_and_compress`, and a field check of what MINK can build in `docs/language/WHAT_YOU_CAN_BUILD.md`.

### Changed
- The known-limitations list no longer says code signing is planned. The files are not code-signed and that is
  not planned; compare the published SHA-256 to check a download.


### Fixed
- Calls into Windows with no arguments (`GetTickCount64`, `GetCurrentProcessId`, `GetLastError` and others) through `rt_sys_call` always returned 0. They now make the call. A function that could not be found returns 0 instead of crashing.

- SQL `UPDATE` and `DELETE` no longer change every row when they meet text they do not understand (`SET n = n + 1`, a misspelt `WHERE`). They now return an error and leave the data alone. A closing `;` is no longer stored inside a value.

- `base64_decode_alloc` and `base64_url_decode_alloc` decoded lowercase letters as uppercase ones, so most decoded text was wrong. They now decode correctly.

- A MINK program can now read a file that another program has open for writing, such as a live log. Before, the read failed with a sharing violation and returned nothing.

- `mink explain` now explains every runtime error, E-R01 to E-R15. The memory-leak error E-R06, the one people meet first, used to answer "unknown error code".

## 1.0.5

### Added
- **Windows file association.** `.mink` files get an icon and a name, right-click Run, Check, Build and
  Edit, a New > MINK Source File entry, a preview pane and search support, and a Settings > Default apps
  entry. Double-click opens an editor and never runs a file. Registration only touches your own account.
- **Icons and version information in built programs.** `mink build --icon file.ico` and
  `--no-icon`. `mink resource` adds them to an existing program.
- **`mink setup`.** A step-by-step setup in the terminal with numbered choices and y/n questions.
  `--yes` takes the defaults, `--status` shows the state, `--remove` undoes it. npm installs run it
  automatically.
- **A setup file and a portable zip.** `mink-Setup-<version>.exe` installs for your account without
  administrator rights, shows the license and credit, and removes cleanly from Apps & features. The
  setup window has larger text, light and dark colours, back navigation, About and Help pages.
- **Side-by-side versions.** `mink versions` lists them and `mink use <version>` picks one.
- **`mink upgrade`.** Checks GitHub only when you run it and verifies the download's SHA-256.
- **`mink fmt`.** One layout, no settings, with a check that its output matches the input token for
  token.
- **`mink lsp`.** A language server: errors as you type, completion, hover, go to definition, references,
  rename, outline, signature help and formatting.
- **A VS Code extension** in `editors/vscode`: colours, snippets, Run / Check / Build commands and a
  language-server client.
- **`module::name` calls** for functions in loaded modules.
- **A NOTICE file** that carries the creator credit with every copy.

### Fixed
- A local module with the same name as a standard-library module silently replaced it and caused
  confusing errors. The compiler now says which one was used and which one was ignored.

### Known limits
See [`docs/KNOWN_LIMITATIONS.md`](docs/KNOWN_LIMITATIONS.md).

## 1.0.4
The last release on npm before this sprint.

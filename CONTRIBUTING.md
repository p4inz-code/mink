# Contributing to MINK

Thank you for helping. MINK is made by Atharva Patil at P4inz Interactive Labs and licensed under the
Apache License 2.0. By sending a contribution you agree that it is licensed the same way, and the
copyright line and NOTICE file stay with every copy.

## Your first contribution, from a clean clone

1. Install Windows 10 or newer, [Git](https://git-scm.com) and [Rust](https://rustup.rs) (the stable toolchain).
2. `git clone https://github.com/p4inz-code/mink` and `cd mink`.
3. `cargo build`. The compiler has no dependencies, so this needs nothing else.
4. Try it: `target\debug\mink.exe new hello`, `cd hello`, `..	arget\debug\mink.exe run main.mink`.
5. Run the tests: `cargo test` (about ten minutes). If a few `process` tests fail and you have the setting
   `NoDefaultCurrentDirectoryInExePath` in your environment, remove it for the test run; it is a known cause.
6. Pick something small. Good first changes:
   - fix a sentence in the docs that confused you;
   - add an example to `examples/` and its name to `tests/learning_examples.rs`;
   - add a function to a module in `stdlib/` (every public function needs a row in
     `docs/language/STANDARD_LIBRARY_REFERENCE.md`, and a test checks that);
   - write a package and share it with `mink pack` (see `docs/toolchain/REGISTRY.md`);
   - translate or review an installer language file in `assets/installer/lang/` (mark it reviewed in `LANGUAGES` in
     `assets/installer/installer.js` once a person who reads that language has checked it).
7. Open a pull request. Say what you changed and how you checked it. Small and tested beats large.

Look for issues labelled **good first issue**. If you are unsure whether an idea fits, open an issue first; it is the
quickest way to get an answer.

## Build and test

```
cargo build
cargo test
```

Before you send a change:

- Run the whole test suite, not only the part you touched.
- Run `git status` and look for files you did not mean to change.
- Run `mink fmt --check` on any `.mink` files you edited. Name the path: `mink fmt --check <path>`.
  `mink fmt` with no path does nothing on purpose.

## Rules for the code

- The compiler has no dependencies and forbids unsafe code. Please keep it that way.
- Windows 10 and newer is the target. Linux is frozen.
- Registry changes go through `npm/mink/windows/register-mink-filetype.ps1`, and only under `HKCU`.
- Every error gets a code, a clear message and an entry for `mink explain`.

## Rules for words

Write user-facing text in plain language, short sentences and no hype. Say what happens and what to do
next. Check the result by reading it aloud.

## Reporting bugs

Open an issue with the MINK version, your Windows version, the smallest file that shows the problem and
what you expected. Security problems go through [SECURITY.md](SECURITY.md) instead.

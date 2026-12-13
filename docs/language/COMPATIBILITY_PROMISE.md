# Compatibility promise

What MINK promises about programs you have already written. It starts with 1.1 and is checked by the test suite, not
by good intentions.

## The promise

1. **A program that compiles and runs on MINK 1.x keeps compiling and running on every later 1.x**, with the same
   output, unless it depended on something listed below as not promised.
2. **A change that would break a program is announced one minor release before it happens.** The compiler prints a
   warning that names the change and what to write instead. The old behaviour stays for two minor releases.
3. **Error codes are stable.** `E-T01` keeps meaning a type mismatch. A code is never reused for another meaning; a
   retired code stays in `mink explain` with a note.
4. **Exit codes of the compiler and of the runtime are stable** (runtime errors are 100 plus the code number).
5. **Standard library functions are not removed or changed in meaning within 1.x.** A better version is added under a
   new name, and the old one is marked in the reference.
6. **The package format and the registry index format are versioned** (`format: 1`). A new format is read alongside the old one.

## What is not promised

- The exact bytes of a compiled program, its size, or its speed (it should only get faster).
- The text of error messages and warnings (the code is promised, the sentence may improve).
- The output of `mink doc`, `mink fmt` for code that was not already formatted, and any `--json` field not listed in the docs.
- Behaviour that the compiler's own safety checks make an error today but earlier versions accepted by mistake. Such a
  fix is announced like any breaking change and listed under **Fixed** in the changelog.
- Anything marked "not yet" or "experimental" in the documentation, and the contents of `src/` (MINK is a program, not a library).
- Linux, macOS and WebAssembly targets until they have their own stable release.

## How it is kept

- `testapps/` and the `examples/` that the suite runs (`tests/learning_examples.rs`) are compiled and run by every
  change. A change that makes one fail is rejected.
- A breaking change needs a changelog entry under **Changed** and a deprecation warning one release earlier.
- The contributor suite (programs written by other people) grows toward 50 programs; each one is a promise kept.

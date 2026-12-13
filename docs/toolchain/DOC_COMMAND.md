# `mink doc`

Written for MINK 1.1. Turns the `///` comments above declarations into plain HTML pages.

```text
mink doc <path> [--out <folder>] [--check]
```

- `<path>` is a `.mink` file, or a folder searched for `.mink` files (folders named `target`, `mink-doc` or starting with
  a dot are skipped).
- `--out <folder>` is where the pages go. The default is `mink-doc` in the current folder.
- `--check` writes nothing. It fails (exit code 1) and lists every public function without a doc comment, which is
  useful in a build script. A public function is one whose name does not start with `_`.

## Writing doc comments

Put `///` lines directly above a `fn`, `struct`, `enum` or `const`, with no blank line between:

```mink
/// Adds two numbers.
///
/// The result is `a + b`.
fn add(a: Int, b: Int) -> Int {
    return a + b;
}
```

A blank `///` line starts a new paragraph. Text between backticks becomes inline code. HTML in a comment is escaped, so it
shows as written.

## What it writes

- `index.html` lists every file with how many public items it has and how many are documented.
- One page per file lists the public declarations with their signatures and documentation. A declaration with no comment
  says "No documentation yet." Names that start with `_` are helpers and are not listed.
- The pages hold no scripts and make no network requests, and two runs on the same source write the same bytes.

## Not there yet

Links between pages, a search box, and documentation for struct fields and enum variants. The compiler's own standard library
uses `//` comments, so `mink doc stdlib` lists the declarations without text until those comments are turned into `///`.

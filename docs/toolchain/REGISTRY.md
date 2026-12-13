# Registry v1: `mink pack`, `mink search`, `mink add <name>`

Packages written in MINK can be shared as one file and installed by name. The first version is small on purpose: a
package file, an index, and a hash check.

## Making a package

A package is a folder with a `mink.toml` and an entry file named after the package.

```text
greeter/
  mink.toml        [package] name = "greeter", version = "1.2.0"
  greeter.mink     the code other programs load with  mod greeter;
  README.md
```

```powershell
mink pack greeter
```

This writes `greeter/dist/greeter-1.2.0.minkpkg` and prints its SHA-256 and the line to put in the index. The file holds
`mink.toml`, every `.mink`, `.md` and `.txt` file, and files named LICENSE, NOTICE or README. It leaves out programs,
hidden folders (`.git`, `.mink`), `dist`, `target` and `node_modules`. A file over 16 MB, a package over 64 MB or more
than 2000 files is refused.

## The index

The index is one JSON file. Version numbers are compared as numbers (`1.10.0` is newer than `1.9.0`).

```json
{ "format": 1,
  "packages": {
    "greeter": {
      "description": "Says hello",
      "versions": {
        "1.2.0": { "file": "greeter-1.2.0.minkpkg", "sha256": "<64 hex digits from mink pack>" }
      }
    }
  } }
```

`MINK_REGISTRY` says where the index is: a folder that holds `index.json`, the path of an index file, or an
`https://` address. Without it MINK reads the public index at
`https://raw.githubusercontent.com/p4inz-code/mink-registry/main/index.json`. A `file` that is not a full address is read
next to the index. Web addresses are fetched with `curl.exe`, which comes with Windows 10 and newer.

## Installing

```powershell
mink search hello            # name or description contains the text
mink add greeter             # newest version, declared as ^1.2.0
mink add greeter --version =1.0.0
```

`mink add <name>` (without `--path`) does this, in order:

1. Reads the index and picks the newest version that satisfies the requirement.
2. Downloads the package file and checks its **SHA-256 against the index before anything is unpacked**.
3. Reads the package's own `mink.toml` and refuses it if its name or version differ from the index entry.
4. Checks every path in the file (relative, no `..`, no drive letters, no Windows device names) and unpacks it into
   `.mink/registry/<name>/<version>/` in your project.
5. Adds `registry = ".mink/registry"` under `[sources]` and the dependency under `[dependencies]`, then installs
   and writes `mink.lock` as for any other dependency.

If the registry cannot be reached, `add` still works for packages that are already in one of your `[sources]`; the
registry error is printed as a note only when the add then fails. A wrong hash, an unknown name or a version that does
not exist stops with a message and changes nothing in the project.

In the program, `mod greeter;` loads the package like any other module.

## What is not there yet

- Publishing: for now a package is added to the public index by a pull request that adds its file and index entry.
- `mink install` does not fetch registry packages that are listed in `mink.toml` but missing on disk; run `mink add`.
- Signatures: the hash proves the file is the one the index lists, not who wrote it. The index is the trust root.
- Namespaces: a package's names share the program's one namespace, so two packages with the same function name
  clash. Real modules are planned (stage 1.9).

Tests: `tests/registry.rs` (the whole flow offline, a wrong hash, an unknown name, a lying package) and the unit
tests in `src/package/registry.rs` (path rules, damaged package files, index parsing).

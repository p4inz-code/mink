# Threat model: the two places MINK fetches code

MINK contacts the network in exactly two situations, and only when the user asks: the **update check** in the setup
window and **`mink add <name>`** from a registry. Nothing runs in the background, and the compiler never downloads
anything while building.

## 1. The update check (`src/installer/update.rs`)

| Question | Answer |
| --- | --- |
| What is downloaded? | The latest-release document from `api.github.com/repos/p4inz-code/mink/releases/latest`; if the user clicks "Download and check", the setup file and its `.sha256`. |
| From where? | Only addresses that start with `https://github.com/p4inz-code/mink/releases/download/`. An asset with any other address in the feed is ignored. |
| Who signs off the hash? | The release publisher: the `.sha256` file is a release asset next to the setup file. There is no separate signing key (code signing was dropped by the owner). |
| What happens on a mismatch? | The file is not written to disk and the window says the download was refused. |
| Is the new setup run automatically? | No. The window prints the path and tells the user to close it and run the file. |
| What can a malicious feed do? | Name a version or a page: the page link is shown and opened only by a click. It cannot make MINK fetch from another host or run anything. |
| What if GitHub itself is compromised? | The hash and the file come from the same place, so an attacker who controls both wins. Mitigation: the owner can publish the hash in a second place (site, release notes); a user can compare by hand. This is a stated limit, not solved. |
| Tests | `the_update_check_downloads_only_a_file_whose_hash_matches`, `the_feed_is_read_and_only_trusted_addresses_are_followed`. |

## 2. The registry (`src/package/registry.rs`)

| Question | Answer |
| --- | --- |
| What is downloaded? | An index (`index.json`) and, for `mink add`, one package file (`.minkpkg`): plain text of `mink.toml` and source files. |
| From where? | `MINK_REGISTRY` (a folder, a file or a web address) or the public index in the `p4inz-code/mink-registry` repository. Web fetches use `curl.exe`. |
| Who signs off the hash? | The index. Each version lists the SHA-256 of its package file. The index is the trust root: whoever can change the index can change what installs. For the public registry that is a pull request the owner merges. |
| What happens on a mismatch? | Nothing is unpacked, the manifest is untouched, and the command fails with both hashes shown. |
| What does the package file cannot do? | Contain a program or a hidden folder (only `.mink`, `.toml`, `.md`, `.txt` and LICENSE/NOTICE/README are packed, and unpacking checks every path): no `..`, no absolute or drive paths, no device names, no duplicate names, bounded sizes (16 MB a file, 64 MB, 2000 files). It cannot lie about its name or version (checked against the index). |
| What can a malicious package do? | **Its source is compiled into your program when you `mod` it, so it runs with your program's rights.** The hash proves it is the file the index lists, not that it is safe. Read a package before you depend on it, as with any dependency. |
| Typosquatting and name takeover | Names are first-come in the index; the owner reviews each pull request. There is no automatic publishing, which removes the usual takeover path. |
| Dependency confusion | A package in a project's own `[sources]` and one from the registry share the resolver's order (sorted by source name, deterministic); `mink.lock` records the source and checksum of every installed package. |
| Tests | `tests/registry.rs` (wrong hash, unknown name, missing version, lying package), unit tests for path rules and damaged files. |

## What is not covered yet

- No package signatures. A signature would add a second key to trust; the plan is to revisit it when the registry has
  outside publishers.
- No sandbox: a package is code. A future `mink audit` could list what a dependency calls (files, network, processes).

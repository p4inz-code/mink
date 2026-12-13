# Items only the owner can do

Parked during the unattended run (see [STAGES_0_1_2_QA.md](STAGES_0_1_2_QA.md)). The run keeps building; this list
grows. Each item says what was prepared.

| # | Item | Needed for | Prepared |
| --- | --- | --- | --- |
| 1 | Clean-machine run of install, repair and remove on the college PC (Windows 10 or 11) | Stage 0 gate, then each stage | A script and a checklist (to be written in stage 0) |
| 2 | A person who reads each installer language reviews its text (seven files in `assets/installer/lang/`) | Stage 0 gate | Marked "not yet read by a person" in the window until reviewed |
| 3 | Say "publish" for a release candidate: tag, GitHub release, npm publish | Any release | Drafts and candidates built and tested |
| 4 | Create the VS Code Marketplace publisher account and the winget submission | Stage 1 distribution | Packages and exact steps |
| 5 | Permit use of the Linux system, when the Linux stage comes | Later stage | Nothing |
| 6 | Create the public registry repository `p4inz-code/mink-registry` with an `index.json` (format in `docs/toolchain/REGISTRY.md`); until it exists `mink add <name>` falls back to local sources | Stage 1 gate | Registry code and tests are done |
| 7 | Run the setup window with NVDA or Narrator and in Windows high-contrast mode | Stage 2 accessibility | Measured checks are done and written down |
| 8 | Submit the winget manifest in `packaging/winget/1.0.5` to `microsoft/winget-pkgs` | Stage 3 | Validated with `winget validate`; hash matches the release |

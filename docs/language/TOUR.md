# A guided tour

Start a project, then read these examples in order. Every one is built and run by the test suite
(`tests/learning_examples.rs`), so they always work.

```powershell
mink new hello
cd hello
mink run main.mink          # Hello from MINK!
mink run --time main.mink   # the same, and how long compiling and running took (on stderr)
```

If the compiler shows an error code such as `E-T01`, `mink explain E-T01` says what it means.

| Step | Example in `examples/` | What it teaches |
| --- | --- | --- |
| 1 | `tour_basics` | `math`, `assert`, `encoding`, `random`, `strings`: small modules, one line per idea |
| 2 | `freq_count`, `struct_match_geometry`, `struct_match_dispatch` | counting, structs and `match` |
| 3 | `defer_scope_order`, `defer_resource`, `defer_move_*` | `defer`, moving values, freeing what you own |
| 4 | `fs_util`, `env_report`, `sysinfo`, `system_report`, `proc_util` | files, the environment, other programs |
| 5 | `json_config`, `ini_config`, `cli_args`, `log_util`, `html_page` | reading and writing common formats, command-line arguments |
| 6 | `inventory_db`, `hash_and_compress` | a small database (`sqlite`), hashes and compression |
| 7 | `async_tasks`, `threaded_work` | tasks and threads |
| 8 | `time_zone`, `registry`, `ui_counter`, `ui_form`, `ui_tray`, `clip_history` | Windows: time zones, the registry, windows, the tray, the clipboard |

Step 8 shows the largest program: `clip_history` is a clipboard-history tool that lives in the tray, about 250 lines.
Share your own code with `mink pack` and `mink add` (see `docs/toolchain/REGISTRY.md`).

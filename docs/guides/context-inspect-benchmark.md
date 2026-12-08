# M1 context inspection benchmark

Measured on 2026-12-08 at ivar 0.23.1 (base revision `261187c`) using the
unoptimized Cargo dev build, rustc 1.97.1 and an x86-64 Linux 6.18.66 VM
with two logical CPUs available and an 8 GiB memory limit.

The script generates three synthetic halls with an isolated home, a fixed
manifest and `HALL.md`, and 10, 100 or 1,000 local skill files. Each measurement
runs static `ivar context inspect` in a new process, including startup and
formatting, with stdout redirected to `/dev/null`. Each size gets one warm-up
and seven serial measurements with the OS page cache left warm. The script
does not create or reuse saved token counts.

| Skills | Skill bytes | Wall ms | Input block ops | Output block ops | Peak RSS KiB |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 9,670 | 987.76 (889.00–1007.91) | 0 (0–0) | 0 (0–0) | 80,188 (79,668–80,480) |
| 100 | 96,790 | 932.79 (882.78–1007.61) | 0 (0–0) | 0 (0–0) | 80,532 (79,860–80,856) |
| 1,000 | 968,890 | 1321.16 (1203.02–1442.02) | 0 (0–0) | 0 (0–0) | 83,348 (82,708–83,968) |

Measurements are median (min–max). Block operation counts come from Linux
`wait4` resource usage. Cached reads are outside those counters, so zero
indicates no accounted block I/O during these runs. Peak RSS is the process
high-water mark. Repo worktrees, real harnesses and live MCP catalogs are
outside this benchmark.

```sh
cargo build --all-features
python3 scripts/bench-context-inspect.py target/debug/ivar
```

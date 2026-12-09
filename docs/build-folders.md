# Build folders

Each checkout of this repository builds into its own `target/` folder. Builds on
macOS and Linux stop while the disk is nearly full. This page records why, with the
measurements behind both rules.

## Why checkouts do not share one build folder

Cargo names this repository's own crates by their path inside the workspace, so
every checkout produces the same file names. Cargo decides what to rebuild by
file times, not by which checkout wrote a file. When two checkouts share one
folder (one `CARGO_TARGET_DIR`, or one `build.build-dir`):

- A checkout with older files can get "Finished" on another checkout's build.
  This is how a build once linked a `wenlan-types` built from older source and
  failed with a false "no field" error.
- Even with a guard that forces a rebuild for each checkout, tests are not safe.
  `cargo test` lets go of the folder's lock before it runs the test programs. On
  Cargo 1.95, a two-checkout test (A and B, sharing a build folder) showed A's
  `cargo test` running B's code: B rebuilt while A's first test program ran, and
  A's next test program printed B's answer. Results would be wrong and look normal.
- Every switch between checkouts would rebuild all of this repository's crates,
  and builds from different checkouts would wait on one lock.

Sharing would also save little disk. On 2026-12-09 one worktree's
`target/debug` held 80 GB: 35 GB of incremental data and about 45 GB of test
programs and libraries built from this repository, which differ per checkout.
Third-party crates, the only part two checkouts could share, took about 3 GB.

Turning incremental builds off for tests does not help either. Measured the same
day on `cargo test -p wenlan-mcp --no-run`: the build folder went from 8.3 GB to
8.6 GB (the 3.8 GB of incremental data was replaced by larger test programs), and
rebuilding after a one-line change went from 12 s to 64-70 s.

One guarded exception: `.claude/skills/run-wenlan-app/driver.sh` builds the
desktop app in the main checkout's `target/`. It runs no tests there, marks its own
crates changed before each build, and launches a copy of the app it checks against
its own checkout, so neither problem above reaches it.

## The low-disk stop

`.cargo/config.toml` sets `scripts/cargo-low-disk-linker.sh` as the linker for
macOS and Linux targets. Before each link it checks the free space on the disk the
output goes to; under `WENLAN_BUILD_MIN_FREE_GB` (default 10) it stops the build
with a message saying what to do. Otherwise it runs `cc`, the linker Rust uses
anyway. The first link comes within seconds of a cold build (a build script), and
every later link checks again, so a running build stops once the disk runs low.

- `WENLAN_BUILD_MIN_FREE_GB=0` turns the stop off. CI sets it, because runners
  are thrown away after each job.
- An explicit `CARGO_TARGET_<TRIPLE>_LINKER` in the environment replaces it.
- Windows builds are not covered.
- Settings for one computer (for example `rustc-wrapper = "sccache"`) go in
  `.cargo/local.toml`, which `.cargo/config.toml` reads and git ignores.

## Freeing space

Delete the `target/` folder of a worktree no session is using. Check first that no
process holds files there (`lsof +D <worktree>/target`) and that nothing in it
changed recently. Never delete another session's active build folder.

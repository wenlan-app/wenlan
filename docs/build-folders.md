# Build folders

Each checkout of this repository builds into its own `target/` folder. Builds on
macOS and Linux can be set to stop while the disk is nearly full. This page records
why, with the measurements behind both.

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

`scripts/cargo-low-disk-linker.sh` is a linker that checks the free space on the
disk a link writes to. Under `WENLAN_BUILD_MIN_FREE_GB` (default 10) GB it stops
the build with a message saying what to do; otherwise it runs `cc`, the linker
Rust uses anyway. A cold build links its first build script within seconds, and
every later link checks again. It acts only at links: incremental data written
before the next link, or several links passing the check at once, can still use
the last gigabytes.

It is switched on per computer, in `.cargo/local.toml` of the main checkout, with
an absolute path to that checkout's copy:

```toml
[target.aarch64-apple-darwin]   # your host triple: the `host:` line of `rustc -vV`
linker = "/Users/<you>/Repos/wenlan/scripts/cargo-low-disk-linker.sh"
```

It takes effect only while the main checkout has the committed `.cargo/config.toml`,
which reads `local.toml`; on an older branch both the stop and anything else in
`local.toml` (such as sccache) are silently off.

Checkouts nested inside it (`.claude/worktrees/*`) read the same file, so they get
the same path. It is not committed: a committed relative path becomes a different
absolute path in each checkout. Cargo's rebuild check and sccache's cache key both
include the linker path: on 2026-12-09, in a test with two checkouts sharing a build
folder, a third-party crate rebuilt each time the other checkout built, and in an
sccache test a different linker path was a cache miss.

- `WENLAN_BUILD_MIN_FREE_GB=0` turns the stop off for one command.
- `CARGO_TARGET_<TRIPLE>_LINKER` in the environment replaces it.
- Not covered: Windows, checkouts outside the main checkout (Codex worktrees,
  dev-channel clones, which have their own 40 GB check), and CI.

## Freeing space

Delete the `target/` folder of a worktree no session is using. Check first that no
process holds files there (`lsof +D <worktree>/target`) and that nothing in it
changed recently. Never delete another session's active build folder.

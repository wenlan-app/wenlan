# Online reader, a try on made-up data
Reads a synced Wenlan library and answers an AI tool, with no computer behind it. Read only.

- `core/` shared Rust: PR #2120's version format, newest version, Space limits, word ranking. Build: `cargo build --release --target wasm32-unknown-unknown`, copy the `.wasm` to `src/core.wasm`.
- `src/library.js`, `src/mcp.js`: no host, no storage named. `src/places/`: GitHub, a folder, a packed archive. `src/hosts/`: Cloudflare, Node.
- `tests/made-up/`: written by a real Wenlan (branch claude/account-all, 3e8db32e) from `tests/seed.py`; only its one rule and one skill were written by hand in the same shape.
- `npm test` (set TOOLCHAIN to a folder with miniflare and esbuild): nine tests pass on 2026-12-29, the same questions on both hosts.

Not covered: the ten questions share words with the text on purpose; real search quality is not measured. GitHub was tested with a stand-in, not the real one.

# Documentation Guide

This directory contains user guides and project documentation for contributors and maintainers.

## User guides

- Knowledge, sources, and updates: [English](knowledge-guide.md) · [简体中文](knowledge-guide.zh-Hans.md) · [繁體中文](knowledge-guide.zh-Hant.md) · [Español](knowledge-guide.es-ES.md).
- Advanced setup, models, and data management: [English](setup-and-data.md) · [简体中文](setup-and-data.zh-Hans.md) · [繁體中文](setup-and-data.zh-Hant.md) · [Español](setup-and-data.es-ES.md).

## Structure

- `assets/`: images used by the READMEs.
- `eval/`: evaluation method, receipts, and the README snapshot workflow.

`plans/` and `superpowers/` are gitignored local scratch space for working design docs. They are not part of the repository. Nothing under `docs/` is read by code or CI: the two specs that are live test fixtures live in `crates/wenlan-core/contracts/`, next to the tests that parse them.

## Where a new file goes

A new document goes here, not in the repository root. A page on what must be true for one big feature goes in `product/` (the first one creates the folder); the requirements for each screen stay in `ux/spec.md`. A translated README goes in `readme/`. Web tool configs, the preview pages and the review build's fixtures go in `tooling/`. The root holds only what GitHub, a build tool, a release or an AI tool looks for there, and top-level source folders. `scripts/root_files_check.py` lists what is allowed, and CI refuses anything else. If a tool really needs a new root file, add it to that list with the reason.

## Reading a local plan file safely

If you have a local `plans/` or `superpowers/` directory, treat everything in it as a snapshot of the architecture at the time it was written, never as current guidance. Many are superseded by the daemon-centric layout (`crates/wenlan-types`, `crates/wenlan-core`, `crates/wenlan-server`, `crates/wenlan-cli`), and the Tauri desktop app that older plans describe as a separate repository is now the in-tree `app/` crate. Two of them moved to `crates/wenlan-core/contracts/` precisely because they stopped being plans and became things the build reads.

## Current sources of truth

- Design principles for visual and interaction changes: [design-principles.md](design-principles.md)
- Repository overview and quickstart: `README.md`
- What each big feature must do, with examples and what checks them: [`product/`](product/README.md)
- How the parts fit together, where data lives, what must not break: [`ARCHITECTURE.md`](../ARCHITECTURE.md)
- What a person does and what is left to the agent, and how the app looks: [`DESIGN.md`](DESIGN.md)
- Big choices, why they were made, what was turned down: [`decisions.md`](decisions.md)
- Retrieval, graph, and model details: `technical-foundations.md`
- Contributor workflow and CI commands: `.github/CONTRIBUTING.md`
- Agent and developer conventions: `AGENTS.md` at the repo root (`CLAUDE.md` re-imports it)
- How we check that promises hold, from PR to week, and how a miss becomes a check: [`how-we-check.md`](how-we-check.md)
- Test layers (what runs at L1-L8, where, when, whether it blocks): `test-layers.md`
- Platform code (per-OS data dirs, service registration, GPU backends): `cross-platform.md`
- Release operator runbook: `docs/RELEASING.md`
- AI-assisted install path used by the README: `setup-with-ai.md`
- Intermittent CI failure policy: `ci-flake-policy.md`
- Review-flavor UI environment for realistic native rendering: `review-environment.md`
- Windows Vulkan development and live verification: `windows-vulkan.md`
- Eval sweep results and receipts: `eval-sweep-results.md`
- Code signing and notarization for the desktop app: `code-signing.md`
- What Wenlan protects and from whom, for security review (draft): `threat-model.md`
- What to walk, test and ask before a person sees a change: `before-a-person-sees-it.md`
- How a lead hands work to a worker session and gets the answer back: `workers.md`

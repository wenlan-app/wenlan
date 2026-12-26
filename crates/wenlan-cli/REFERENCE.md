# CLI runtime-bundle discovery

`wenlan doctor` and `wenlan setup` discover an app bundle for checking or refreshing `~/.wenlan/bin`.

`WENLAN_BUNDLE_DIR` optionally supplies the first bundle-discovery candidate. The value must be nonempty and point to a directory containing the platform's app marker (`wenlan-app` or `wenlan-app.exe`) and all three runnable runtime binaries (`wenlan`, `wenlan-server`, `wenlan-mcp`, with `.exe` on Windows). The home-bin directory itself is never accepted as an app bundle. An invalid candidate is skipped, and discovery continues with the current executable's directory, the recorded MCP bundle path, and platform defaults in that order.

When `WENLAN_BUNDLE_DIR` is unset or empty, discovery starts with the current executable's directory, then checks the recorded MCP path and platform defaults. `wenlan doctor` only changes `~/.wenlan/bin` when called with `--repair`; release `wenlan setup` refreshes it automatically. A debug build, or either `WENLAN_DATA_DIR` or `ORIGIN_DATA_DIR` being set, disables setup's automatic refresh. `WENLAN_BUNDLE_DIR` selects a bundle candidate only: it does not isolate `HOME` or the data directory and does not itself force a write.

## `wenlan tool` and the tool-backed commands

`wenlan tool`, the `wenlan pages read | write | rename | move | delete | history | restore | links` commands, `wenlan memories pending | confirm | forget | history` and `wenlan sources read` start a `wenlan-mcp` and speak MCP to it over stdio, so they act as an AI caller and never as the person. The binary is the `wenlan-mcp` beside the running `wenlan` (with `.exe` on Windows); `PATH` is not searched, and a missing one is an error that names the reinstall command.

`WENLAN_MCP_BIN` names the `wenlan-mcp` to start instead. It is for tests, which point it at a stand-in; when set, that path is started as given and the sibling is not looked for.

`WENLAN_MCP_IN_TERMINAL` is set by the CLI on the `wenlan-mcp` child it starts for these commands, and never by an AI tool's own MCP server. It tells the child that its receipt is printed in a terminal, so the Open and Undo lines are written for someone already at a prompt. It is internal process wiring, not a user configuration setting.

## Tray helper, start and stop signaling

`WENLAN_TRAY_STOP_URL` is set by the tray process on CLI child commands. `wenlan service stop` uses this URL as the health endpoint to identify the daemon instance that owns that tray, so stopping one custom instance does not signal the default daemon. It is internal process wiring, not a user configuration setting.

The daemon starts and stops the tray helper itself (`wenlan-server/REFERENCE.md`, "Menu bar icon supervisor"); the CLI only reports on it. `wenlan start` first removes what 0.23.x left behind (its login registration, checked against the receipt it wrote, and a running helper) and then waits up to 10 s for `tray-visible.lock` or `tray-app.lock` to say who shows the icon. `wenlan stop` writes `tray.stop` for a leftover helper but never waits for it: the helper's Quit item runs `wenlan stop`, so waiting would deadlock. All that is left of the old icon command is a hidden `cleanup` subcommand that the Windows uninstaller runs. The CLI tests use `WENLAN_TEST_TRAY_EXECUTABLE` to point at a stand-in helper. `WENLAN_ICON_REGISTRATION_TEST_CHILD` and `WENLAN_TEST_TRAY_CHILD` mark subprocess re-entry in the start-time cleanup test; they are test-only flags that prevent recursive parent setup and let the fake child hold the tray locks until the cleanup signals it.

## Request defaults and daemon recovery

- Request defaults: `WENLAN_AGENT_NAME` supplies the CLI identity when no explicit
  agent name is given; `WENLAN_DEFAULT_SPACE` is an overridable CLI/MCP fallback, while
  the strict `WENLAN_SPACE` lock wins over both explicit and default values. With none
  of them, the CLI and the stdio MCP server use the Space their working folder points
  at (`wenlan_types::folder_space`); a test that must not pick one runs outside a
  repository whose folder name is a registered Space.
- Daemon recovery: on a connect failure to a loopback host the CLI starts the registered
  background service once and re-polls health before failing. `WENLAN_NO_AUTOSTART=1`
  turns that off — every test harness and CI job must set it so a run can never start the
  developer's daemon. The `autostart.off` marker file in the data root is the persistent
  equivalent (`wenlan background off` writes it).

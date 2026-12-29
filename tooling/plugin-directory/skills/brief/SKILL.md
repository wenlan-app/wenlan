---
name: brief
description: "Catch up on a project in Wenlan: where it stands and what is open. Add a topic to include related memories and decisions. Use when the person asks to catch up or where they left off. Invoked as `/wenlan:brief [topic]`."
---

# /wenlan:brief

Call `brief` once. Pass `topic` only when the person gave one, and `space` only when
they named a project.

If two Wenlan connections offer the tool, use the one that is not `wenlan-web`.

Show, in this order and in the person's language: the last summary, what is
active, what is waiting, and related notes when a topic was given. Leave out ids
and version numbers.

- No project was found: ask which project they mean. Do not guess.
- The project has no brief yet: say that `/wenlan:handoff` writes the first one.
- The tool is missing or cannot connect: say so. If `wenlan-web` is not connected,
  say that this needs the free Wenlan app from <https://wenlan.app>, with Web access on. Then
  follow "Connect" in the `wenlan` skill.

This only reads. Change nothing.

---
name: handoff
description: "Save where the work stands to the project's brief in Wenlan, only when the person asks to hand off or wrap up. Invoked as `/wenlan:handoff [project]`."
---

# /wenlan:handoff

Run this only when the person asks. It updates the project's brief and nothing else.
If two Wenlan connections offer the tool, use the one that is not `wenlan-web`.

1. Call `brief`, with `space` when the person named a project. If no project is
   found, ask which one. If it says some items were not shown, call it again with
   that `offset`. Keep the version of the brief and of each item.
2. From this conversation, work out what was finished, what is still open and what
   is new.
3. Call `handoff` once with the same `space`:
   - `summary`: a few sentences on where things stand, with the brief's version as
     `expected_version`, or 0 when there is no brief yet.
   - `mutations`: `add` new open work, `complete` what is done, `edit` or `move` an
     item that changed, using its exact id and version. Leave the others alone.
4. If it reports a conflict, call `brief` again and redo only that part, once.

Then say in one or two lines what was saved. If the tool is missing or cannot
connect, say it was not saved, and why:

- `brief` works but `handoff` is missing: the access is Search only, and saving needs
  "Search and write".
- `wenlan-web` is not connected: this needs the free Wenlan app from
  <https://wenlan.app>, with Web access on.

Then follow "Connect" in the `wenlan` skill.

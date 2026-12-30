---
name: capture
description: "Save one thing to Wenlan when the person asks: a decision, preference, lesson or fact. Use when they say \"remember this\" or \"save that\". Invoked as `/wenlan:capture <content>`."
---

# /wenlan:capture

Save what the person asked to keep. If it is not clear what, ask.

Call `capture` with:

- `content`: one idea as a full sentence, with the reason when they gave it, in the
  person's language. Keep names as they wrote them.
- `memory_type`: `decision`, `preference`, `lesson`, `gotcha`, `fact` or `identity`.
- `entity` and `entity_type`: the main person, project or tool, when there is one.
- `said`: the one to three lines of this conversation it comes from, word for word.
- `space`: only when the person named a project.

If two Wenlan connections offer the tool, use the one that is not `wenlan-web`.

Several ideas are several calls. Never save passwords, keys, or anything the person
did not ask to keep.

To correct something already saved, find it with `recall` and pass its id as
`supersedes`.

Then say in one line what was saved, and where. If the result says it waits for
review, say that instead. If the tool is missing or cannot connect, say it was not
saved, and why:

- `recall` works but `capture` is missing: the access is Search only, and saving needs
  "Search and write".
- `wenlan-web` is not connected: this needs the free Wenlan app from
  <https://wenlan.app>, with Web access on.

Then follow "Connect" in the `wenlan` skill.

When the person asks for a page, follow "Write a page" in the `wenlan` skill.

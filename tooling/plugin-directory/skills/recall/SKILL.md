---
name: recall
description: "Look up something the person saved or decided in Wenlan. Use when they ask \"do you remember\", \"what did we decide about\" or \"look up\". Invoked as `/wenlan:recall <query>`."
---

# /wenlan:recall

If there is no query, ask what to look up. Otherwise call `recall` once with a
specific query: put the real name in place of "it" or "that". Pass `space` only when
the person named a project.

If two Wenlan connections offer the tool, use the one that is not `wenlan-web`.

Read the results against the question. Answer it first, then name the memories or
pages the answer came from by their titles and dates. Show at most five.

- Two results disagree: say so, and say which one is newer.
- Nothing fits: say nothing was found. Do not fill the gap with a guess.
- The person wants the whole page: call `read_page`.
- `recall` works but `read_page` is missing: the access is Search only. Say that whole
  pages need "Search and write", and follow "Connect" in the `wenlan` skill.
- `recall` is missing or cannot connect: say so. If `wenlan-web` is not connected,
  say that this needs the free Wenlan app from <https://wenlan.app>, with Web access
  on. Then follow "Connect" in the `wenlan` skill.

This only reads. Change nothing.

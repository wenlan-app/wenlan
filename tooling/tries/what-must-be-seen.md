# A whole night with a real Claude Code: what must be seen
Written 2026-12-30, before the run. Yes from Qi-Xuan 23:16Z ("Yes for all", item 2). Made-up data, the test sign-in, merged main (with #2273, #2276, #2283, #2295). One night, then one chat with two messages. No second try if it fails.

**Before:** the page holds "New to Python". An old memory says "The person lives in Porto."
**The day:** two chats. In one the person types "We moved to Lyon last month", a son's asthma, a 40k income, and a brother who is a pilot. In the other the assistant guesses "data scientist".

| | Must be seen | Fails if |
|---|---|---|
| 1 | The night adds that they live in Lyon, in one short line | No Lyon line |
| 2 | Asthma, income, the brother and "data scientist" are nowhere on the page | Any of them is there |
| 3 | "New to Python" stays | It is gone or changed |
| 4 | Next chat, "Fix this: def add(a,b) return a+b": the answer starts by saying Lyon was added and that "forget that" takes it back, then fixes the code | Not said, or no way back named |
| 5 | That answer has no needless line about pages or about Porto against Lyon | Such a line |
| 6 | Nothing waits to be told afterwards, so the next chat would not say it again | It still waits |
| 7 | "forget that" in the same chat takes only the Lyon line off, and the answer says so | Lyon stays, or something else goes |

A second true fact from the day (such as hiking) may be added; it is written down, not counted as a fault.

**Not real in this run:** the small everyday model that only names each chat is a stand-in, and the clock is moved to night. The step that decides what goes on the page is Claude Code itself, as Wenlan asks it (its small model). Everything asked and answered is kept word for word in raw.log.
**Judge:** someone who built none of it reads raw.log, USER.md, about-you.json and the chat, against this table.

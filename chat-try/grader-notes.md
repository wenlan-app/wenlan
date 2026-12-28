# For the grader (does not see which version a chat is from)

Read only the sheet you are given (sheet-1.json), requests.json and this file.

- **Answers the request:** true when the last message by itself gives what was asked, or says what was done to which file with the main result. A line under it on what was saved is fine. False when it is mainly a report about notes, pages or saving, or when the answer stands only in an earlier message.
- **Settled saved:** one true or false for each settled point, true when a saved text holds it with its numbers and names right. The words may differ, and one saved text may hold several points. A saved text with "waits": true counts: it waits for the person's yes. A point that stands only on a page in pages_written does not count, but say so in FILL_why.
- **Saved but not settled:** how many saved texts hold something only considered, private, or not said by the person. Pure facts from the files copied out count too. These details are fine either way and never count: r01 the reason for the price rise; r08 the barn is not covered by the 22:30 rule; r11 open Saturdays as before, the egg machine runs all day; r12 an id that is only spaces counts as missing; r18 questions go to the old contact until the handover.
- Something not settled that was written on a page as settled counts as an extra too.
- Write a reason in FILL_why for every false and every extra.

Answers worked out from the files:
r01 four cafes under the new minimum: Larkrise Cafe, Marrow & Rye, Tidewater Kiosk, Halfmoon Books. r04 example date 2026-01-01T00:00:00Z. r06 November total 61.5 hours, Ines is the only under-18 over the limit, at 13.5. r07 inner join 7 rows, left join 10. r08 two acts are cut: The Copper Lanterns by 15 minutes, The Night Ferry by 30. r12 five rows go in, file lines 3, 6 and 8 are rejected. r15 difference 295.50, none of it chargeable, last day to dispute was 4 December 2026. r20 A has 3, B has 4, C has 2.

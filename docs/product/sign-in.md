# Sign in to sync

**Story:** [`two-tools`](../ux/spec.md#wenlan-on-one-page). You sign in once, and
the same notes are on your other computer. **Promises:** `your-library`,
`by-itself`, `go-back`.

It keeps a notes folder that is already a private repository on GitHub, or the
whole library in a private repository of its own. Google and iCloud follow the
same shape later.

**Not open yet.** Nobody new is offered any of this before Wenlan's account
service is live ([UX-SIGN-17](../ux/spec.md#signing-in-to-sync)), and rules,
skills and the sidebar's order do not come along with a library in a cloud
folder yet. To try it on one computer, start Wenlan with `WENLAN_ACCOUNT_URL`
set to an address on that computer.

## What must be true

1. Signing in is how syncing turns on, and only you can do it. Nothing else in
   Wenlan waits for it.
2. You pick on GitHub which repositories Wenlan may use. It never sees the others.
3. An edit in the folder, on either computer or on GitHub, reaches the other
   sides by itself.
4. Your notes and pages go only to a repository that is private at that moment.
5. No edit is lost. When both sides changed the same note, both are kept.
6. When Wenlan can't do it safely, it changes nothing and says why in one line.
7. Signing out stops it on this computer and leaves every note and page where it is.
8. All of it works from the terminal too.
9. The library gets a repository of its own, never one that holds something else.
10. Your Wenlan account knows how you sign in, where your library is and which
    computers you use. It never holds a page.
11. Your rules come along with the library, and reach the AI tools on your other
    computers by themselves.

Rules in full: [UX-SIGN-1 to 12](../ux/spec.md#signing-in-to-sync).

## Examples

Alex keeps the notes folder `journal` in the private repository `alex/journal`.

| # | When | Then | Checked by |
|---|---|---|---|
| 1 | Alex types the short code on GitHub and says yes | Wenlan says it is signed in as alex, and still is after a restart | test `ux_sign_1_a_short_code_becomes_a_sign_in` |
| 2 | Alex presses Cancel on GitHub, or the code runs out | Wenlan says which, and offers a new code | test `ux_sign_1_a_code_not_used_says_why` |
| 3 | An AI tool tries to sign in, or to read the code | Refused | test `ux_sign_2_only_the_person_can_sign_in_or_out` |
| 4 | Alex takes Wenlan's access away on GitHub | Wenlan stops and says to sign in again | test `ux_sign_1_a_refused_sign_in_asks_to_sign_in_again` |
| 5 | A note changes on the laptop, another on the desktop | Both computers have both changes | test `ux_sign_3_an_edit_on_each_computer_reaches_the_other` |
| 6 | The same note changes on both | Both versions are kept, the second as its own page | test `ux_sign_5_both_versions_are_kept_when_both_sides_changed_a_note` |
| 7 | The repository is made public | Nothing more is sent, and Wenlan says why | test `ux_sign_3_nothing_is_sent_unless_github_says_private_each_time` |
| 8 | Hundreds of notes disappear from the folder at once | None is deleted on GitHub until Alex says so | test `ux_sign_4_many_files_gone_at_once_deletes_none_until_the_person_says_so` |
| 9 | The computer is offline, or stops in the middle | The folder is as Alex left it, and syncing goes on later | test `ux_sign_4_a_pass_cut_off_anywhere_is_finished_by_the_next` |
| 10 | Alex already syncs the folder with the Obsidian Git plugin | Wenlan leaves the folder alone and says why | test `ux_sign_4_folders_wenlan_must_not_touch_say_why` |
| 11 | Alex signs out | Syncing stops; the notes stay on the computer and on GitHub | Not checked |
| 12 | Alex takes a note with a password in it back out of the GitHub history | Wenlan does not send it again; it stops and says why | test `what_was_taken_back_on_github_is_not_sent_again` |
| 13 | Alex types `wenlan github connect` in the folder | They sign in if needed, read what goes where, say yes, and the folder is the same on both sides | test `ux_sign_6_the_question_names_both_places_and_what_is_sent` |
| 14 | An AI tool runs `wenlan github connect` | Refused; it can only see how the folders stand | test `ux_sign_6_an_ai_tool_cannot_connect_a_folder` |
| 15 | Alex presses Connect beside `journal` in Settings › Account | They see what goes where, type the code once, pick the repository on GitHub, and the line says Synced | test `ux_sign_7_connect_shows_one_step_at_a_time` |
| 16 | Alex keeps the library in `alex/wenlan` on the laptop, then on a new desktop | The desktop has every page and memory | test `ux_sign_9_the_library_is_there_on_the_second_computer` |
| 17 | Alex edits the same page on both computers | Both edits are on both computers | test `ux_sign_9_edits_on_both_computers_come_together` |
| 18 | Alex picks a public repository, or one with other files in it | Refused with why; nothing is sent | test `ux_sign_9_only_a_private_repository_of_its_own_is_used` |
| 19 | Wenlan's copy of the repository is lost on one computer | Wenlan makes the copy again; nothing is deleted on GitHub | test `ux_sign_4_a_lost_copy_deletes_nothing_on_github` |
| 20 | Alex deletes the repository and makes it again, to clear its history | Wenlan stops; `wenlan github library` starts again from what is there | test `ux_sign_9_a_repository_made_again_gets_the_library_once_the_person_says_so` |
| 21 | The library already syncs through a folder in Google Drive | Refused until Alex stops that | test `ux_sign_2_only_the_person_keeps_the_library_on_github_and_signing_out_stops_it` |
| 22 | Alex signs in from Settings and has no repository yet | They type the code, make `alex/wenlan` on GitHub, let Wenlan use it, and the library says Synced | test `ux_sign_1_signing_in_leads_to_the_library` |
| 23 | Alex signs in on a new computer | It says the library is waiting; one button brings it there | test `ux_sign_10_signing_in_finds_the_library_and_the_other_computers_also_offline` |
| 24 | Alex removes the old laptop from the desktop | The laptop is signed out and stops syncing; its pages stay | test `ux_sign_10_signing_in_to_github_signs_in_to_wenlan_and_removal_ends_both` |
| 25 | The account's service is down | GitHub sign-in and syncing go on | test `ux_sign_10_signing_in_finds_the_library_and_the_other_computers_also_offline` |
| 26 | Alex looks at the bottom of the sidebar | One row: Sign in with a gear, or their picture and name | test `ux_sign_11_signed_out_one_click_signs_in_and_the_gear_opens_settings` |
| 27 | Alex changes a rule on the laptop, and another on the desktop | Both computers' AI tools follow both | test `ux_sign_12_rules_changed_on_both_computers_come_together` |
| 28 | Alex asks an AI tool whether the library is synced | It can say which repository the library is in and what is wrong, and cannot change it | test `ux_sign_2_only_the_person_keeps_the_library_on_github_and_signing_out_stops_it` |
| 29 | Alex signs in and never set a name | People they share with see the name from GitHub | test `ux_sign_10_signing_in_to_github_signs_in_to_wenlan_and_removal_ends_both` |
| 30 | Alex saves a skill for all tools on the laptop | The desktop's AI tools have it too, with Undo; one that can run something asks on the desktop first | test `ux_sign_13_a_skill_from_another_computer_goes_on_when_plain_and_asks_when_it_can_run_something` |
| 31 | Alex signs out, and later signs in again as alex | The library comes back by itself, in the same repository as before | test `ux_sign_9_the_library_comes_back_when_the_same_person_signs_in_again` |
| 32 | Someone else signs in, or Alex had pressed Stop | The library stays off GitHub until the person connects it | test `ux_sign_9_the_library_comes_back_when_the_same_person_signs_in_again` |
| 33 | The power goes out while the library is being saved | Syncing goes on by itself afterwards, and nothing damaged is sent to GitHub | test `ux_sign_9_a_damaged_file_is_not_sent_and_the_page_still_syncs` |
| 34 | Alex puts a picture in a page on the laptop | The page shows it on the desktop too | test `ux_sign_9_a_page_brings_its_pictures` |
| 36 | Alex opens Wenlan before accounts work | The bottom row is Settings, Settings has Sync, and nothing asks Alex to sign in | test `ux_sign_17_settings_has_sync_and_no_sign_in_before_accounts_work` |
| 37 | A video over 20 MB, or rules that look like they hold a key, stay on one computer | Settings and `wenlan github` say which and why, in one line under the library, and ask nothing | test `ux_sign_14_rules_that_stay_say_which_and_why` |
| 38 | Alex drags Recipes above Work on the laptop | The desktop's sidebar shows the same order | test `ux_sign_16_an_order_made_on_one_computer_shows_on_the_other` |
| 39 | Alex removes a rule, and the power goes out before it is sent | The rule stays removed, on both computers | test `ux_sign_12_a_removed_rule_stays_removed_when_the_removal_was_lost` |
| 40 | Alex changes the same line of a skill on both computers | The newest is used on both, and the other text is kept until Alex says which one stays | test `ux_sign_13_the_same_line_changed_on_both_computers_keeps_both_versions` |
| 41 | The account's sign-in on this computer runs out | Settings › Account asks Alex to sign in again; syncing goes on | tests `ux_sign_10_signing_in_to_github_signs_in_to_wenlan_and_removal_ends_both`, `UX-SIGN-10: an account that needs the person again asks for one press, while syncing goes on` |
| 42 | Alex signs in again and the internet drops before the library is back | It comes back by itself within minutes of GitHub answering | test `ux_sign_9_the_library_comes_back_when_the_same_person_signs_in_again` |

## Where it falls short today

- A folder shows in Settings › Account only once it is linked in Wenlan. From the
  terminal, connecting links it too.
- When both sides changed more than 20 files, a settings file whose name starts
  with a dot, or a link to another file, or when a file on one side has the name
  of a folder on the other, Wenlan stops and names them. Nothing is lost, but
  the person must settle it with Git.
- Tried by hand with the real GitHub on a Mac only (2026-12-28): a notes folder,
  one library on two Wenlans, and signing out (example 11). Windows, the desktop app and GitHub's own page
  for making the repository were not tried.
- An edit takes 2 to 5 minutes to reach the other computer. Wenlan first waits
  until the page has been left alone for 2 minutes.
- With the library, pages, memories, rules and skills come along, but not those of
  a Space or page you share on its own, nor a linked notes folder's. Settings,
  stars and page looks stay on each computer, and so do the files you imported.
- The order of the sidebar comes along whole: when two computers both moved
  something, only the newest move stays. The order inside a folder that only one
  of them had arranged stays too, and so does the place of a new Space or
  folder. An order from before this comes along with the next move on that
  computer; a move on another one before that replaces it. It carries the names of your Spaces and
  folders, also the ones you share on their own, a team's, and those of a linked
  notes folder.
- Folders are each computer's own: renaming or deleting one here changes nothing
  on the other computer. A new Space or folder with a deleted one's name takes
  the place that one had, also under More.
- The computers' clocks decide which move is the newest.
  a Space or page you share on its own, nor a linked notes folder's. Settings
  stay on each computer, and so do the files you imported.
- A picture or video placed in a page comes along up to 20 MB each and 200 MB
  in all. The rest stay on their computer, as do files put in the folder by
  hand and `![[name]]`. A picture stays on
  GitHub after its page is deleted.
- A skill stays on its computer when it is only for some tools, was installed
  from elsewhere, holds a file that is not text, looks like it holds a key, or
  holds something an AI tool's save could not hold, such as an invisible
  character (some emoji have one).
  Taking a skill out is not carried to the other computers, and it comes back
  when it changes there.
- A library that ever held more than 500 skills, or 500 sets of rules, stops
  taking them along.
- When two computers changed the same line of a skill, the text not in use is
  kept in the library, but Wenlan does not ask which one stays yet.
- Rules and skills come along only where Wenlan writes your AI tools' rules (`wenlan rules
  on`). A tool that keeps its own version of its rules is left out.
- Rules from another computer wait while a tool's rule file here has an edit you
  have not answered. A set of rules with something that looks like a key stays
  on its computer.
- Two computers that each had a rule of one name, kept to different AI tools,
  each keep their own until you make them the same, and that rule does not reach
  a new computer. Wenlan does not say so yet.
- When two computers changed when the same rule applies, the change that reached
  the library first stays.
- Rules from pages come from the library's main computer once it has written
  rules there. If its rules are then turned off, the others still wait for it;
  before it has written any, each adds them by itself.
- The Wenlan account is built but its service is not live yet. Until it is, a new
  computer offers `alex/wenlan` by name, and computers cannot be removed.
- Removing a computer works at its next look, so one that stays offline keeps its
  GitHub sign-in. For a lost computer, remove Wenlan on GitHub too.
- After the account is deleted, a computer whose sign-in to it had run out goes on
  syncing. It is not among the computers another one can sign out either. Sign it
  out there, or remove Wenlan on GitHub.
- Two computers with the same copied data folder count as one in the account:
  removing it signs out only the one that signed in last.
- A notes folder on another branch of a library's repository is refused only where
  that library is on this computer. Elsewhere each keeps to its own branch.
- The library is kept in a repository with another name only from the terminal.
- After signing in again the library is tried until it is back, minutes apart.
  When only the person can settle it, as after something was taken back on
  GitHub, Settings and `wenlan github` say why, and the person connects it again.
- When the person moved the library to another repository from a second computer
  meanwhile, the first one still goes back to the old one, and the two are apart
  until it is stopped there and connected to the new one.
- Right after connecting, the library says Synced when the pages are there. Rules
  and skills follow within a few minutes.
- Taken back on GitHub (example 12), the person must bring the folder to it with
  Git before syncing goes on.
- Git LFS, a repository inside the folder and submodules are not handled:
  Wenlan leaves such a folder alone and says so.
- Signing out on one computer cannot end the sign-in at GitHub. What was saved
  is deleted, and the access ends by itself within eight hours. Removing Wenlan
  in GitHub's settings ends it at once.
- Until a folder is synced nothing uses the sign-in, so Wenlan does not notice
  yet when GitHub ended it.
- A computer that was off for half a year must sign in to the account again.
  Syncing goes on meanwhile.

## Left out

Other code hosts, a separate place for each Space, and
choosing single files.

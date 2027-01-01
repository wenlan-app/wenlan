# Team

A team is one Wenlan that stays on and hosts some Spaces for several people.
When the owner asks in this chat to invite someone, change their Spaces or
remove them, call `ask_to_change_team` once. Give the person's name as
`person` and use one of these actions.

| Request | Action | Spaces |
|---|---|---|
| Invite Amy to Design | `invite` | `[{"space":"Design","access":"read"}]` |
| Let Amy edit Design and read Sales | `change_spaces` | `[{"space":"Design","access":"edit"},{"space":"Sales","access":"read"}]` |
| Remove Amy | `remove` | Leave out `spaces` |

For an invite or access change, give the full list. Ask for any missing names
or unclear permissions. Use `[]` only for an explicit whole-team invitation
or to take away all Spaces. Only the person's yes in the question box counts.
Give Wenlan's reply once. If the tool is missing or can't ask here, point to
Wenlan's **People** screen. Never use the terminal to answer for them.

For other requests, resolve the command once:

```bash
W="$(PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"; command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
```

You run `status`. The person does the rest in Wenlan or with the full command below in their
own terminal, filled in with the names they gave. Check with `status`
afterwards. Wenlan refuses these commands from an AI tool.

| The user wants | Command |
|---|---|
| See the team here, or the teams this computer joined | You run `"$W" team status` |
| Start a team on this computer | They run `wenlan team start "<team name>"` (add `--as "<their name>"` when the command asks for it) |
| Help a person share a page with the team | Tell the person to use the app's **Share → With <team>** flow, or, in their own terminal, run `wenlan team create-space "<name>"` and then `wenlan team publish page "<ID>" --space-id "<SPACE ID>"`. The terminal publish shows a review and requires the person to type `yes`; do not run it on their behalf. |
| A new link for someone who lost theirs | They run `wenlan team new-key "<name>"` |
| Join a team with an invite link | Only the person can join. Tell them to open the link, or to run `wenlan team join "<link>"` in their own terminal. |
| Leave a team | They run `wenlan team leave` (add the team's name when this computer is on more than one) |
| Stop letting the team reach this computer | They run `wenlan team stop` |

## Rules

- Ask for a missing team or person's name. To join, the person needs the
  link they were sent. They open it themselves.
- **An invite link is that person's key.** Wenlan copies it to the owner's
  clipboard after their yes. Tell them to send it privately. If copying fails,
  point to **New invite link** under **People** in Wenlan. Never ask for the
  link in chat or repeat it. Keep it out of memory, pages, Briefs, Activity
  and logs.
- **Remove, leave and stop change who can reach what.** Say in one line what
  will happen with the command. "Who is on the team?" is `status`, never
  `remove`.
- When a command fails, relay its message as it is: it already says what to
  do next. Do not retry with different arguments the user did not give.
- Do not publish or share on a person's behalf. The app flow and the terminal
  `publish` confirmation are actions for the person.
- The team gets the pages a person publishes, plus any cited memories that
  person ticks while reviewing. Other memories, sources and Spaces stay on
  each computer.
- A teammate who does not want to install Wenlan opens their invite link in a
  browser; it shows how to connect their AI tool.

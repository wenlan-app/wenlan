# Team

A team is one Wenlan that stays on and hosts some Spaces for several people.
Everything here runs through the `wenlan` command on this computer. Resolve it
once:

```bash
W="$(command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
```

You run `status`. The rest changes who can reach what, so only the person can
do it: on the Team page in Wenlan, or with the one full command below in their
own terminal, filled in with the names they gave. Check with `status`
afterwards. Wenlan refuses these commands from an AI tool.

| The user wants | Command |
|---|---|
| See the team here, or the teams this computer joined | You run `"$W" team status` |
| Start a team on this computer | They run `wenlan team start "<team name>"` (add `--as "<their name>"` when the command asks for it) |
| Help a person share a page with the team | Tell the person to use the app's **Share → With <team>** flow, or, in their own terminal, run `wenlan team create-space "<name>"` and then `wenlan team publish page "<ID>" --space-id "<SPACE ID>"`. The terminal publish shows a review and requires the person to type `yes`; do not run it on their behalf. |
| Invite someone | They run `wenlan team invite "<name>"` (add `--access "<Space>"` or `--access "<Space>:read"` only when the user named a Space for them) |
| A new link for someone who lost theirs | They run `wenlan team new-key "<name>"` |
| Join a team with an invite link | Only the person can join. Tell them to open the link, or to run `wenlan team join "<link>"` in their own terminal. |
| Leave a team | They run `wenlan team leave` (add the team's name when this computer is on more than one) |
| Remove someone | They run `wenlan team remove "<name>"` |
| Stop letting the team reach this computer | They run `wenlan team stop` |

## Rules

- Ask for what is missing (the team's name, the person's name, the link)
  instead of making one up.
- **An invite link is that person's key.** The command prints it once in the
  user's terminal; tell them to send it privately and not to paste it here. If
  they do, never put it in a memory, a page, a Brief or a session log, and never
  repeat it.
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

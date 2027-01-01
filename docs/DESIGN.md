# Design

What a person does in Wenlan and what is left to the agent, then how the app looks,
written down so a person or an AI tool can match both without guessing. The first
part covers every surface: screens, the terminal and AI tools. The look covers the
desktop app and the browser build, which share the same code. The website has [its own](https://github.com/7xuanlu/wenlan-site/blob/main/DESIGN.md).

The next section decides: it holds for every design, new or already shipped. The rest
describes what is there. Exact values live in [`app/ui/index.css`](../app/ui/index.css)
and win over this page. What a screen shows and how it behaves is set by the
[UX spec](ux/spec.md); where a requirement there says otherwise, the spec wins.

## Person and agent

A person's attention is the scarce thing, so a design spends it only where a person
is needed. Start every design, and every review of one, by listing each step and who
does it.

1. **The person says what it is for, judges what is good, and OKs what deletes for
   good, publishes or gives access.** Beyond that they only look. Every other step is the
   agent's or Wenlan's: collect, describe, sort, link, find, keep up to date. A small
   removal that can be undone goes ahead, and the person is told right after, with Undo.
   What updates, shows or asks: [the UX spec](ux/spec.md#when-wenlan-updates-shows-or-asks).
2. **Never ask for what a file, the chat or Wenlan already knows.** Read it, or work it
   out, and say what was assumed so it can be corrected. When nothing says, show "not
   known": never invent a fact, and never ask for it up front.
3. **Screens are for looking and deciding.** No form to fill in and no upkeep to do. A
   fix is said in words to an agent or made on the page itself.
4. **An agent gets the thing, its state and past decisions about it in one call, and
   records what came of it without being told.** It is sent what this step needs, not
   everything there is.
5. **Help, don't force.** Offer specific, useful help, and never assume one way of
   working. Each step is useful by itself, in any order, and a layout is an offer, not a
   requirement. The person can change or undo any result by hand where they see it. Their
   own words, layout and folders are kept as they made them: Wenlan may notice and
   suggest, but starts rearranging them by itself only when they ask, and they can turn
   that off. Where the UX spec lets a small change go ahead, they are told, with Undo.
6. **Give the data and the places to show it, not one way to work.** Wenlan keeps the
   data, gives agents tools to read and change it, and has places to show it: the AI tool
   and Wenlan's own pages, as Markdown, HTML or whatever fits. How a task looks and works
   there is for the person and their agent; where the UX spec sets a screen, it wins. A
   pattern, such as picking side by side, can be supported. It is used when the person
   asks for it or it suits the task, never as the only way. Steps that need the person's
   own yes (`permission`) stay as they are, wherever they are shown.
7. **Cut the person's work, not the value they see.** For each step, ask which it is: work
   a person isn't needed for (cut it, or finish it for them), or a moment they see Wenlan
   helped (keep it, or make it clearer). Where the UX spec shows what was done, show it
   where they already are, in the fewest words. No boasts, and no notice when nothing
   happened.

| Step | The person | The agent, or Wenlan |
|---|---|---|
| Collect | Names a place once, if at all | Takes in what is there, and what arrives later |
| Describe | Nothing | Reads the thing and fills in the facts |
| Find | Says what they want | Brings the few that fit, with where each was used |
| Choose | Picks | Shows the choices in whatever way fits |
| Remember why | Says it once, in passing | Saves it with the thing |
| Keep it right | OKs what deletes for good | Notices what moved, changed or went out of date |

So a step left to a person needs one of four reasons:

- `intent`: only they know what they want, or two things they decided disagree.
- `judge`: only they can say it is good.
- `permission`: it deletes for good, publishes, gives access or changes what they locked.
- `look`: they are opening, searching or filtering what they read, or undoing.

"The agent might get it wrong" is not one: go ahead, say so and offer Undo. A step with
no reason moves to the agent or goes away. That is about what a design asks for: a way
to change the result by hand stays (rule 5), out of the way of those who don't need it.

What checks this: the pull request's "Person and agent" section, which CI compares with
the change (`scripts/person_agent_check.py`), and the independent reviewer's question of the
same name in [before a person sees it](before-a-person-sees-it.md). Design changes
to what is already shipped still start with a sketch the maintainer OKs.

## The feel

A quiet place to read and think: dark ink or cool paper, thin borders, little
shadow, few accent colors. The text is the loudest thing on the screen.

## Color

Always use a token, never a color value in a component. People can install custom
themes, which work by changing the tokens. `app/ui/cssTokenGuard.test.ts` fails when
a quoted value in a `.ts` or `.tsx` file is just a hex or rgb color, apart from
black and a short list of exceptions. It misses a color inside a longer value
(`"1px solid #abc"`, `bg-[#abc]`) and colors in CSS files, so take care there.

| Use | Token | Dark | Light |
|---|---|---|---|
| App background | `--mem-bg` | `#191C24` | `#FCFCFB` |
| Cards and panels | `--mem-surface` | `#202430` | `#FFFFFF` |
| Main text | `--mem-text` | `#F1EFE8` | `#1A1A2E` |
| Supporting text | `--mem-text-secondary` | `#C9C8D1` | `#586174` |
| Borders | `--mem-border` | `#333A4B` | `#E3E7EE` |
| Primary buttons, selected items | `--mem-accent-indigo` | `#A9AEF2` | `#5E58C8` |
| Page highlights, focus outlines on page and Wiki screens | `--mem-accent-page` | `#8FB3EA` | `#5E58C8` |
| Text on the accent | `--mem-text-on-accent` | `#11131A` | `#FFFFFF` |
| Links in reading text | `--mem-link` | `#9095D8` | `#5E58C8` |

- Warning, success and danger each have a background, text and border token:
  `--mem-status-warning-bg`, `-text`, `-border`, and so on. Use the three together.
- The `--kg-*` colors name kinds of things (a person, a project) on the map and on
  their own pages. Do not use them as decoration.
- For a lighter tint, mix a token with `color-mix(...)` instead of adding a color.
- The shared settings controls use `--mem-focus-ring` for their focus outline. Match
  the screen you are on.
- Check both themes. The app follows the computer's setting until the person picks
  one.

## Type

| Font | Token | For |
|---|---|---|
| Instrument Sans | `--mem-font-body` | Everything by default |
| Fraunces | `--mem-font-heading` | Page and section titles, 20px and up |
| JetBrains Mono | `--mem-font-mono` | Code, commands and small uppercase labels |

Pick a size by its job, not its number:

| Job | Token | Size |
|---|---|---|
| Uppercase label | `--mem-text-label` | 12px |
| Caption, time, status | `--mem-text-meta` | 13px |
| Button, input, menu | `--mem-text-control` | 14px |
| Description, error, warning | `--mem-text-description` | 14px |
| Row title, main body | `--mem-text-md` | 15px |
| Card or list title | `--mem-text-card-title` | 16px |
| Page or section title | `--mem-text-xl` | 20px |
| Setup step title | `--mem-text-2xl` | 26px |
| Home, Wiki and Spaces title | `--mem-destination-title-size` | 34px |

Nothing is smaller than 12px in this scale. The sizes were raised in September
2026 because the older ones read too small. Some older screens still use smaller
text, or the heading font below 20px; do not copy that.

## Spacing and density

Spacing sits on a 4px grid: `--mem-space-1` (4px) to `--mem-space-12` (48px).
Tailwind's spacing classes are on the same grid and are preferred in `className`.
Use the tokens in inline styles and CSS.

Controls on Wiki, Space and page screens are 34px high (`--mem-control-height`).
Icon buttons there are 32px with a 16px icon. The shared settings controls are 32px
high, or 26px for the small button and select.

## Corners

Aim for an element not to share the corner size of the box it sits in.

| Token | Size | For |
|---|---|---|
| `--mem-radius-lg` | 12px | Cards, panels, most dialogs |
| `--mem-radius-md` | 8px | Shared buttons and inputs, cards inside cards |
| `--mem-radius-sm` | 6px | Badges, small buttons, menus, controls on Wiki, Space and page screens |
| `--mem-radius-full` | round | Pills, dots, switches |

Themes change roundness through one number, so a fixed pixel radius in CSS or an
inline style fails `app/ui/cssTokenGuard.test.ts`. The test misses fixed-pixel
Tailwind classes such as `rounded-[10px]`; do not use them.

## Depth

Borders carry the structure. Use a shadow only for something that floats
(`--mem-shadow-overlay`) or lifts on hover (`--mem-shadow-raised`).

## Icons

Use [Phosphor](https://phosphoricons.com/) (`@phosphor-icons/react`) for a new
icon. Older screens draw their own; match the neighbours when you change one of
those. An icon takes its color from the text around it. A button with only an
icon needs a spoken label (`aria-label`).

## Motion

150ms for hover and color changes (`--mem-dur-fast`), 400ms for something
arriving (`--mem-dur-enter`). Anything that moves needs a version for people who
ask for reduced motion.

## Shared components

Look here before building a control:

| Need | Use |
|---|---|
| Button, switch, input, select, card, status chip, loading shape | `app/ui/components/memory/settings/primitives.tsx` |
| "Are you sure?" | `confirmAction` in `app/ui/lib/confirmAction.ts`, never the browser's own `confirm()`; or `ConfirmActionButton` in `primitives.tsx` to ask in place |
| A page's reading layout | `app/ui/components/memory/DetailLayout.tsx` |
| A list screen's layout | `app/ui/components/memory/CollectionLayout.tsx` |

Buttons come in four kinds: `primary`, `secondary` (the default), `ghost` and
`danger`.

## Words

One thing has one name in each language, such as "page", never "note"
(UX-WORDS-1). Copy goes in `app/ui/i18n/resources.ts`, in every language the app
ships.

## Before you finish

Put the changed screen next to the screens around it, in both themes, and answer
the questions in [before a person sees it](before-a-person-sees-it.md).

## Not decided: ask first

- Moving older screens with hand-written sizes and spacing onto these tokens.
- One icon set everywhere.

# Design principles

Read this page before changing how Wenlan looks or how a person moves through
it. It gathers decisions that are already written down or enforced by a check;
it adds none. The requirements for one screen are in [`docs/ux/spec.md`](ux/spec.md),
and where a requirement there says otherwise, the spec wins. If a choice is covered by
neither, ask the maintainer. What a person does and what is left to the agent comes
first: [person and agent](DESIGN.md#person-and-agent).

## Look and layout

1. **A changed screen matches the screens and tabs around it, and shows only what the person needs there.** Why: layout, borders and contrast are judged side by side with the neighbours, not alone. Source: [before a person sees it](before-a-person-sees-it.md), Look.
2. **Components take their colors from the tokens in `app/ui/index.css`.** Why: custom themes recolor the app through those tokens, so a literal color ignores the theme. Source: `app/ui/cssTokenGuard.test.ts`, "component color literal guard".
3. **Corners use the radius scale.** Why: themes change roundness through one scale, so a fixed pixel radius ignores it. Pills, circles and square corners stay literal. Source: `app/ui/cssTokenGuard.test.ts`, "corner radius guard".
4. **A page that has a designed view still has its text one click away.** Why: the view is a way to read the page, not a second copy of it. Source: `docs/ux/spec.md`, UX-LOOK-1 and UX-LOOK-2.
5. **A designed view that cannot be shown gives the text and says why.** Why: the page stays usable when its view fails. Source: `docs/ux/spec.md`, UX-LOOK-3.
6. **The map and its replay have a version for reduced motion.** Why: the map's flights jump and the replay's changes are marked at once, so the change is still understood without animation. Source: `docs/ux/spec.md`, the map and replay requirements ("With reduced motion…").

## Words and languages

7. **A page has one name in each language, and Chinese text says 空間/空间, not "Space".** Why: a person should recognise a page as the same thing on every screen. Source: `docs/ux/spec.md`, UX-WORDS-1 (test `app/ui/i18n/pageNaming.test.ts`).
8. **Visible copy is keyed in `app/ui/i18n/resources.ts` and kept in step across the supported languages.** Why: the app ships in English, Traditional Chinese and Simplified Chinese. Source: `app/ui/AGENTS.md`, "Where to look" and "Conventions".
9. **English copy fits at the widths the spec names, and at 1280 and 2000 px.** Why: wording that fits at one width can wrap badly at another. Source: [before a person sees it](before-a-person-sees-it.md), Words.

## How a person moves through it

10. **Every changed screen answers the questions in [before a person sees it](before-a-person-sees-it.md).** They cover removing and undoing, duplicates, counts, long lists, navigation, error wording, the next step, reviews, and behaving the same on the web, the CLI and an AI tool. Why: those questions are asked again by the independent reviewer before a person sees the change.

## Not decided yet: ask the maintainer

This page has no rule for typography, spacing, icons or density, for reduced
motion outside the map and its replay, or for one name per thing beyond pages
and Spaces: follow the screens around the change, and ask before setting a new
direction.

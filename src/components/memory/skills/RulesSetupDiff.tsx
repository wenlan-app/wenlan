// SPDX-License-Identifier: AGPL-3.0-only
import { useTranslation } from "react-i18next";
import { rulesSetupDiffParts, rulesSetupMessage } from "./rulesSetupText";

const newlineCode = "no_final_newline";
/** The header Wenlan writes at the top of a file it manages: not the person's text. */
const managedHeader = /^<!-- managed by Wenlan\b.*-->$/u;

export function RulesSetupDiff({ diff, codes = [], skipBlank = false, hide, exact = false, hideMoved = false, fileNames = false }: {
  readonly diff: string;
  readonly codes?: string[];
  /** Leave out added or removed lines with no text, which show as a bare + or −. */
  readonly skipBlank?: boolean;
  /** Leave out changed lines whose text matches, such as fields the card already shows. */
  readonly hide?: RegExp;
  /** Show paths as written. For text an AI proposed: the person approves exactly what it says. */
  readonly exact?: boolean;
  /** Leave out a line removed in one place and added word for word in another: it moved, it did not change. */
  readonly hideMoved?: boolean;
  /** Show a Markdown file's name in a masked path (the Bring in preview). */
  readonly fileNames?: boolean;
}) {
  const { t } = useTranslation();
  const lines = diff.split("\n");
  const rows: { text: string; change: "added" | "removed" }[] = [];
  let newlineOnly = codes.includes(newlineCode);
  let hasFile = false;
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    if (line.startsWith("--- ") && lines[index + 1]?.startsWith("+++ ")) {
      hasFile = true;
      index++;
      continue;
    }
    if (!hasFile) continue;
    const hunk = /^@@ -\d+,(\d+) \+\d+,(\d+) @@$/u.exec(line);
    if (!hunk) continue;

    let remaining = Number(hunk[1]) + Number(hunk[2]);
    let newlineMarkers = 0;
    let afterHeader = false;
    const start = rows.length;
    // Use the hunk's line count so authored lines that look like headers stay visible.
    while (index + 1 < lines.length) {
      const next = lines[index + 1];
      if (next === "\\ No newline at end of file") {
        newlineMarkers++;
      } else if (remaining > 0 && (next.startsWith("+") || next.startsWith("-"))) {
        remaining--;
        const blank = !next.slice(1).trim();
        const header = managedHeader.test(next.slice(1));
        // The managed header and the blank line Wenlan writes under it.
        if (header || (afterHeader && blank) || (skipBlank && blank) || hide?.test(next.slice(1))) {
          afterHeader = header;
          index++;
          continue;
        }
        afterHeader = false;
        rows.push({ text: next.slice(1), change: next.startsWith("+") ? "added" : "removed" });
      } else {
        break;
      }
      index++;
    }
    // A final newline change is encoded as the same line removed and added back.
    if (remaining === 0 && hunk[1] === "1" && hunk[2] === "1" && newlineMarkers === 1
      && rows[start].text === rows[start + 1].text) {
      rows.length = start;
      newlineOnly = true;
    }
  }

  if (hideMoved) {
    const added = new Set(rows.filter((row) => row.change === "added").map((row) => row.text.trim()));
    const removed = new Set(rows.filter((row) => row.change === "removed").map((row) => row.text.trim()));
    const moved = rows.filter((row) => added.has(row.text.trim()) && removed.has(row.text.trim()));
    if (moved.length) rows.splice(0, rows.length, ...rows.filter((row) => !moved.includes(row)));
  }
  const notes = codes.filter((code) => code !== newlineCode).map((code) => rulesSetupMessage(t, code));
  if (!rows.length && !notes.length) {
    if (newlineOnly) notes.push(rulesSetupMessage(t, newlineCode));
    else if (diff.trim()) notes.push(rulesSetupMessage(t));
  }
  return rows.length || notes.length ? (
    <div className="rules-setup-diff" dir="auto">
      {rows.map(({ text, change }, index) => (
        <div key={index} data-change={change} dir="auto">
          {change === "added" ? "+ " : "− "}{exact ? withoutBullet(text)
            : <RulesSetupPathText text={withoutBullet(text)} fileNames={fileNames} />}
        </div>
      ))}
      {notes.map((note, index) => <div key={index} dir="auto">{note}</div>)}
    </div>
  ) : null;
}

/** Text with each path Wenlan hides drawn as a marked token; see [`rulesSetupDiffParts`] for `fileNames`. */
export function RulesSetupPathText({ text, fileNames = false }: { readonly text: string; readonly fileNames?: boolean }) {
  const { t } = useTranslation();
  return rulesSetupDiffParts(text, fileNames).map((part, at) => part.hidden
    // A path stays private; the token says so instead of reading as broken text.
    ? <span key={at} className="rules-setup-hidden-path" role="img" aria-label={t("rulesSetup.hiddenPathHint")}
      title={t("rulesSetup.hiddenPathHint")}>{t("rulesSetup.hiddenPath")}</span>
    : part.text);
}

/** A rule line's own "- " bullet would sit next to the +/− mark and read as a
 *  second change, so the card shows the rule without it. */
function withoutBullet(text: string): string {
  return text.replace(/^[-*] (?=\S)/u, "");
}

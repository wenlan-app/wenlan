// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { listLinkedVaults } from "../../../lib/tauri";
import { LINKED_VAULTS_QUERY_KEY } from "./LinkedVaultAsk";
import "../page/NoteReviewNotice.css";

const HIDDEN_KEY = "wenlan-vault-kept-hidden";

/** Per vault and side, the `since` of the kept notes the person hid. */
type Hidden = Readonly<Record<string, number>>;

function readHidden(): Hidden {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(HIDDEN_KEY) ?? "{}");
    return stored && typeof stored === "object" ? stored as Hidden : {};
  } catch {
    return {};
  }
}

/**
 * When many notes go from a linked vault, or many of their pages, at once,
 * Wenlan deletes none of the copies on the other side. This says so, why, and
 * what to do. So it does for notes Git left a conflict in, which wait. It goes
 * away by itself once both sides agree again; hidden, it returns only when more
 * notes go or wait later.
 */
export function LinkedVaultKept() {
  const { t } = useTranslation();
  const [hidden, setHidden] = useState(readHidden);
  const vaults = useQuery({ queryKey: LINKED_VAULTS_QUERY_KEY, queryFn: listLinkedVaults, retry: false, refetchInterval: 10_000 });
  const kept = (vaults.data?.vaults ?? [])
    .flatMap((vault) => (["keptPages", "keptNotes", "gitConflict"] as const).map((side) => ({ vault, side })))
    .flatMap(({ vault, side }) => {
      const held = { keptPages: vault.kept_pages, keptNotes: vault.kept_notes, gitConflict: vault.conflicts }[side];
      const key = `${side}:${vault.path}`;
      return held && held.since > (hidden[key] ?? 0) ? [{ vault, side, key, ...held }] : [];
    });
  const hide = (key: string, since: number) => {
    const next = { ...hidden, [key]: since };
    setHidden(next);
    try {
      localStorage.setItem(HIDDEN_KEY, JSON.stringify(next));
    } catch {
      // Without storage it stays hidden until Activity is opened again.
    }
  };
  return <>{kept.map(({ vault, side, notes, since, key }) => {
    const title = t(`sourceAccess.${side}`, { count: notes.length, name: vault.folder });
    return <div key={key} className="note-review-notice" role="group" aria-label={title}>
      <div className="note-review-notice__content">
        <span className="note-review-notice__summary">{title}</span>
        <p className="note-review-notice__message">{t(`sourceAccess.${side}Body`)}</p>
        <details className="note-review-notice__message">
          <summary>{t("sourceAccess.keptWhich")}</summary>
          <div className="note-review-notice__list">
            {notes.map((note) => <div key={note}>{note.replace(/\.md$/i, "")}</div>)}
          </div>
        </details>
      </div>
      <div className="note-review-notice__actions">
        <button type="button" className="note-review-notice__button note-review-notice__button--quiet" onClick={() => hide(key, since)}>
          {t("sourceAccess.keptHide")}
        </button>
      </div>
    </div>;
  })}</>;
}

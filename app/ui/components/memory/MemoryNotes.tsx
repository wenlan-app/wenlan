// SPDX-License-Identifier: AGPL-3.0-only
import { useTranslation } from "react-i18next";
import type { MemoryNote } from "../../lib/tauri";
import { usePersonReadRefused } from "../../web/NotConnectedNote";
import { ToolMark } from "./assets/toolMarks";
import "./memorySources.css";
import { NotePathAction } from "./NotePathAction";

type MemoryNoteStateKey =
  | "sourceAccess.memoryNoteChanged"
  | "sourceAccess.memoryNoteGone"
  | "sourceAccess.memoryNoteRefused"
  | "sourceAccess.memoryNoteSame"
  | "sourceAccess.memoryNoteSaysSame"
  | "sourceAccess.memoryNoteStart"
  | "sourceAccess.memoryNoteUnchanged";

interface MemoryNotesProps {
  readonly memoryContent: string;
  readonly notes: readonly MemoryNote[];
  readonly isPending: boolean;
  readonly error: unknown;
}

/** A long memory comes back with its own line breaks; only the words count. */
const words = (text: string) => text.trim().split(/\s+/).join(" ");

function noteStateKey(note: MemoryNote, memoryContent: string): MemoryNoteStateKey {
  switch (note.state.state) {
    case "changed": return "sourceAccess.memoryNoteChanged";
    case "gone": return "sourceAccess.memoryNoteGone";
    case "refused": return "sourceAccess.memoryNoteRefused";
    case "whole":
      if (words(note.state.text) === words(memoryContent)) return "sourceAccess.memoryNoteSame";
      if (!note.copied) return "sourceAccess.memoryNoteSaysSame";
      if (words(note.state.text).startsWith(words(memoryContent))) return "sourceAccess.memoryNoteStart";
      return "sourceAccess.memoryNoteUnchanged";
  }
}

export function MemoryNotes({ memoryContent, notes, isPending, error }: MemoryNotesProps) {
  const { t } = useTranslation();
  // The frame already says this tab is not connected.
  const refused = usePersonReadRefused(error);
  if (isPending || refused) return null;
  if (error) return <section className="memory-notes"><h3>{t("sourceAccess.memoryNotes")}</h3><p role="alert">{t("sourceAccess.memoryNotesFailed")}</p></section>;
  if (notes.length === 0) return null;

  return (
    <section className="memory-notes">
      <h3 className="memory-detail-subsection">{t("sourceAccess.memoryNotes")}</h3>
      {notes.map((note, index) => <div className="memory-note-block" key={`${note.tool}:${note.file}:${index}`}>
        <div className="memory-note-tool"><ToolMark tool={note.tool} /> {note.tool_name || note.tool}</div>
        <p className="memory-note-state">{t(noteStateKey(note, memoryContent))}</p>
        {note.state.state === "whole" && <p className="memory-note-text">{note.state.text}</p>}
        {note.state.state !== "gone" && <NotePathAction path={note.file} desktopLabel={t("sourceAccess.notePathOpenTheNote")} />}
      </div>)}
    </section>
  );
}

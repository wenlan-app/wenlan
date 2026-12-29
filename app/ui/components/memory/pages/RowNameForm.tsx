// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState, type ReactNode } from "react";

/** A row of the list while its name is typed: Enter or a click elsewhere
 *  renames it, Escape leaves it. A refused name stays to be fixed. */
export function RowNameForm({ icon, name: current, label, maxLength, onSave, onClose }: {
  readonly icon: ReactNode;
  readonly name: string;
  readonly label: string;
  readonly maxLength?: number;
  /** Resolves to why the name was refused, or null once it is saved.
   *  `refocus`: put the keyboard back on the row. */
  readonly onSave: (wanted: string, refocus: boolean) => Promise<string | null>;
  readonly onClose: (refocus: boolean) => void;
}) {
  const [name, setName] = useState(current);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => { inputRef.current?.focus(); inputRef.current?.select(); }, []);
  const rename = async (refocus: boolean) => {
    if (pending.current) return;
    const wanted = name.trim();
    if (!wanted || wanted === current) { onClose(refocus); return; }
    pending.current = true;
    setError(null);
    const refused = await onSave(wanted, refocus);
    pending.current = false;
    if (refused === null) return;
    setError(refused);
    inputRef.current?.focus();
  };
  return <form className="notes-folder-rename" data-sidebar-escape-scope="true" onSubmit={event => { event.preventDefault(); void rename(true); }}>
    {icon}
    <input ref={inputRef} aria-label={label} aria-invalid={error ? true : undefined} value={name} maxLength={maxLength}
      onChange={event => { setName(event.target.value); setError(null); }}
      onBlur={() => {
        if (!document.hasFocus()) return; // Another window came forward: still being typed.
        if (error) onClose(false); else void rename(false);
      }}
      onKeyDown={event => {
        if (event.key !== "Escape" || event.nativeEvent.isComposing) return;
        event.preventDefault(); event.stopPropagation();
        pending.current = true; // The blur as the row closes must not rename.
        onClose(true);
      }} />
    {error && <p role="alert">{error}</p>}
  </form>;
}

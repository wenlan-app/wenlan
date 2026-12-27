// SPDX-License-Identifier: AGPL-3.0-only
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Lightbulb } from "@phosphor-icons/react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import {
  uploadSourceFiles,
  uploadDroppedFile,
  takeBackUploads,
  checkFolder,
  ingestWebpage,
  listZoteroCollections,
  type UploadOutcome,
  getDaemonVersion,
  daemonMeetsFloor,
  openFile,
  addSource,
  removeSource,
  syncRegisteredSource,
  type SourceTypeStr,
} from "../../../lib/tauri";
import { rememberSync } from "./FilesNotRead";
import { readAddEntries, type AddEntry } from "./addEntry";
import { forgetLink, linkName, saveLink } from "./saveLink";
import ZoteroSourceDialog from "./ZoteroSourceDialog";
import LinkVaultDialog from "./LinkVaultDialog";
import { ImportFlow } from "../../ChatImport/ImportFlow";
import SourceDialog from "./SourceDialog";
import { rememberAddedFolder } from "./FolderImportOrganize";
import { Trans, useTranslation } from "react-i18next";
import { isWebBuild } from "../../../web/runtime";

const SKIP_REASON_KEY = { format: "sourceAccess.reasonFormat", tooBig: "sourceAccess.reasonTooBig", noText: "sourceAccess.reasonNoText", tooBigToDrop: "sourceAccess.reasonTooBigToDrop" } as const;
const FILE_TYPES = ["pdf", "docx", "md", "txt", "zip"];
/** A dropped file's bytes go to the app through one message; a bigger file
 *  is picked instead, which hands over only its path. */
const MAX_DROP_BYTES = 50 * 1024 * 1024;

/** One thing the person added while the dialog is open. */
interface AddedRow {
  id: number;
  name: string;
  state: "working" | "done" | "failed";
  detail?: ReactNode;
  undo?: () => Promise<void>;
  /** A folder or file followed where it is. What was read from it stays when
   *  it is disconnected, so this is never called Undo. */
  disconnect?: () => Promise<void>;
  /** A link saved just now, whose text can be written or changed by hand. */
  link?: { url: string; title: string; content: string };
}

function folderName(path: string): string {
  return path.replace(/\\/g, "/").replace(/\/+$/, "").split("/").pop() || path;
}
const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

export default function AddSourceMenu({ onClose, start = "menu", onQuickChats, title }: {
  onClose: () => void;
  /** "chats" opens straight at importing past AI chats; "folder" opens the
   *  folder picker at once (an Obsidian vault is recognised from the folder). */
  start?: "menu" | "chats" | "folder";
  /** Where past AI chats can also come in the quick way (copy a prompt into
   *  the AI, paste its answer back), the chats panel offers it first and the
   *  full export as a link under it. */
  onQuickChats?: () => void;
  /** The dialog's title, when the button that opened it named it otherwise. */
  title?: string;
}) {
  const { t, i18n } = useTranslation();
  const qc = useQueryClient();
  const [showZotero, setShowZotero] = useState(false);
  // An Obsidian vault is linked into the Wiki, not read as a source (UX-ADD-3):
  // a folder that is one goes there with that vault already chosen.
  const [vault, setVault] = useState<string | null>(null);
  const [showChats, setShowChats] = useState(start === "chats");
  // With no quick way to offer, past AI chats open straight at the export.
  const [showFullChats, setShowFullChats] = useState(!onQuickChats);
  const [chatExport, setChatExport] = useState<File | string | undefined>(undefined);
  const [text, setText] = useState("");
  const [failure, setFailure] = useState<string | null>(null);
  const [rows, setRows] = useState<AddedRow[]>([]);
  const [dragging, setDragging] = useState(false);
  const nextRow = useRef(0);
  const { data: version } = useQuery({ queryKey: ["daemonVersion"], queryFn: getDaemonVersion });
  const web = isWebBuild();
  const ready = version === undefined ? true : daemonMeetsFloor(version);
  // Zotero answers only while it is open; when it does not, its link stays.
  const zotero = useQuery({ queryKey: ["zoteroCollections"], queryFn: listZoteroCollections, retry: false });

  const refreshSources = useCallback(() => {
    void qc.invalidateQueries({ queryKey: ["registeredSources"] });
    void qc.invalidateQueries({ queryKey: ["sourceDir"] });
    void qc.invalidateQueries({ queryKey: ["indexedFiles"] });
  }, [qc]);

  // The newest is first, next to the box it came from.
  const addRow = (row: Omit<AddedRow, "id">): number => {
    const id = nextRow.current++;
    setRows((current) => [{ ...row, id }, ...current]);
    return id;
  };
  const setRow = (id: number, change: Partial<AddedRow>) =>
    setRows((current) => current.map((row) => (row.id === id ? { ...row, ...change } : row)));

  const addLink = async (url: string) => {
    const id = addRow({ name: linkName(url), state: "working", detail: t("sourceAccess.addReading") });
    try {
      const saved = await saveLink(url, { t, language: i18n.language });
      refreshSources();
      if (!saved.created) {
        setRow(id, { state: "done", detail: t("sourceAccess.alreadyIn") });
        return;
      }
      setRow(id, {
        state: "done",
        name: saved.title,
        detail: saved.linkOnly === "signIn" ? t("sourceAccess.linkNeedsSignIn")
          : saved.linkOnly ? t("sourceAccess.linkUnreadable")
          : t("sourceAccess.linkSaved", { site: new URL(url).hostname.replace(/^www\./, "") }),
        link: { url, title: saved.title, content: saved.content },
        undo: () => forgetLink(url),
      });
    } catch (error) {
      setRow(id, { state: "failed", detail: messageOf(error) });
    }
  };

  /** Follow a folder, or one file, where it is. */
  const follow = async (type: SourceTypeStr, path: string, isFile = false) => {
    const id = addRow({ name: folderName(path), state: "working", detail: t("sourceAccess.adding") });
    try {
      const source = await addSource(type, path, true);
      refreshSources();
      // Where the user lands next shows the import finish once the first
      // read has stored something.
      rememberAddedFolder(source);
      const detail = t(isFile ? "sourceAccess.fileFollowed" : "sourceAccess.folderFollowed");
      setRow(id, { state: "done", detail, disconnect: () => removeSource(source.id) });
      const failed = () => {
        // Not over "Disconnected", when that came first.
        setRows((current) => current.map((row) => (row.id === id && row.disconnect
          ? { ...row, detail: t("sourceAccess.connectedUpdateFailed") } : row)));
        if (start === "folder") toast(folderName(path), { description: t("sourceAccess.connectedUpdateFailed") });
      };
      void syncRegisteredSource(source.id)
        .then((stats) => rememberSync(qc, source.id, stats), (error) => {
          console.warn("[sources] first update failed", error);
          failed();
        })
        .finally(refreshSources);
      // From the welcome, the next thing to see is the pages being written.
      if (start === "folder" && !isFile) {
        toast(t("sourceAccess.connected"), { description: source.path });
        onClose();
      }
    } catch (error) {
      const already = messageOf(error).includes("already registered");
      setRow(id, already
        ? { state: "done", detail: t("sourceAccess.alreadyIn") }
        : { state: "failed", detail: messageOf(error) });
    }
  };

  const addPath = async (path: string) => {
    try {
      const found = await checkFolder(path);
      const full = found.path ?? path;
      if (!found.exists) throw new Error(t("sourceAccess.pathMissing", { path }));
      if (!found.is_dir) {
        // The app reads a zip, and finds a chat export in one; a browser gets it dropped.
        if (!web && /\.zip$/i.test(full)) return addPicked([full]);
        return follow("directory", full, true);
      }
      if (!found.readable) throw new Error(t("sourceAccess.folderPickFailed"));
      if (found.notes_app === "obsidian") setVault(full);
      else await follow(found.notes_app ?? "directory", full);
    } catch (error) {
      // The path stays in the box, to be corrected.
      setText((typed) => typed || path);
      setFailure((shown) => [shown, messageOf(error)].filter(Boolean).join(" "));
    }
  };

  /** Say what a round of files did, in one row, with nothing lost silently. */
  const showOutcome = (id: number, outcome: UploadOutcome, tooBigToDrop: string[] = []) => {
    const { added, already, paths } = outcome;
    const skipped: { name: string; reason: keyof typeof SKIP_REASON_KEY }[] = [
      ...outcome.skipped, ...tooBigToDrop.map((name) => ({ name, reason: "tooBigToDrop" as const })),
    ];
    if (added.length > 0 || already.length > 0) refreshSources();
    if (added.length + already.length + skipped.length === 0) {
      setRows((current) => current.filter((row) => row.id !== id));
      return;
    }
    const taken = added.length > 0 ? added : already;
    setRow(id, {
      state: taken.length > 0 ? "done" : "failed",
      name: added.length > 1 ? t("sourceAccess.addedCount", { count: added.length }) : taken[0] ?? t("sourceAccess.nothingAdded"),
      detail: <>
        {added.length > 0 && <span>{t("sourceAccess.addedSoon", { count: added.length })}</span>}
        {already.length > 0 && <span>{added.length > 0 || already.length > 1 ? t("sourceAccess.alreadyBody", { count: already.length, name: already[0] }) : t("sourceAccess.alreadyIn")}</span>}
        {skipped.length > 0 && <span>{t("sourceAccess.notAdded", { count: skipped.length })}</span>}
        {skipped.map((file) => <span key={file.name}>{file.name} · {t(SKIP_REASON_KEY[file.reason])}</span>)}
      </>,
      undo: paths.length > 0 ? () => takeBackUploads(paths) : undefined,
    });
  };

  const openChatExport = (given: File | string) => {
    setChatExport(given);
    setShowFullChats(true);
    setShowChats(true);
  };

  const addPicked = async (paths: string[]) => {
    const id = addRow({ name: paths.map(folderName).join(", "), state: "working", detail: t("sourceAccess.adding") });
    try {
      const outcome = await uploadSourceFiles(paths);
      showOutcome(id, outcome);
      const chats = paths.find((path) => outcome.chatExports.includes(folderName(path)));
      if (chats) openChatExport(chats);
    } catch (error) {
      setRow(id, { state: "failed", detail: messageOf(error) });
    }
  };

  const addFiles = async (files: File[]) => {
    if (files.length === 0) return;
    const id = addRow({ name: files.map((file) => file.name).join(", "), state: "working", detail: t("sourceAccess.adding") });
    const total: UploadOutcome = { added: [], already: [], skipped: [], chatExports: [], paths: [] };
    const tooBigToDrop: string[] = [];
    let chats: File | undefined;
    try {
      for (const file of files) {
        if (!web && file.size > MAX_DROP_BYTES) {
          tooBigToDrop.push(file.name);
          continue;
        }
        const one = await uploadDroppedFile(file);
        total.added.push(...one.added);
        total.already.push(...one.already);
        total.skipped.push(...one.skipped);
        total.paths.push(...one.paths);
        if (one.chatExports.length > 0) {
          total.chatExports.push(...one.chatExports);
          chats ??= file;
        }
      }
      showOutcome(id, total, tooBigToDrop);
      if (chats) openChatExport(chats);
    } catch (error) {
      // Those before the failure did come in, and can still be taken back.
      if (total.added.length === 0) setRow(id, { state: "failed", detail: messageOf(error) });
      else {
        showOutcome(id, total, tooBigToDrop);
        setFailure(messageOf(error));
      }
    }
  };

  const take = (entries: AddEntry[]) => {
    setFailure(null);
    setText("");
    for (const entry of entries) void (entry.kind === "link" ? addLink(entry.url) : addPath(entry.path));
  };
  const submit = (raw: string) => {
    if (!raw.trim()) return;
    const entries = readAddEntries(raw);
    if (entries) take(entries);
    else setFailure(t("sourceAccess.addNotRecognized"));
  };

  const chooseFiles = async () => {
    setFailure(null);
    if (web) {
      const input = document.createElement("input");
      input.type = "file";
      input.multiple = true;
      input.accept = FILE_TYPES.map((type) => `.${type}`).join(",");
      input.addEventListener("change", () => void addFiles(Array.from(input.files ?? [])));
      input.click();
      return;
    }
    try {
      const picked = await openDialog({
        title: t("sourceAccess.files"), directory: false, multiple: true,
        filters: [{ name: t("sourceAccess.pickerFilter"), extensions: FILE_TYPES }],
      });
      const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
      if (paths.length > 0) await addPicked(paths);
    } catch (error) {
      setFailure(messageOf(error));
    }
  };
  const chooseFolder = async () => {
    setFailure(null);
    try {
      const path = await openDialog({ title: t("sourceAccess.folder"), directory: true, multiple: false });
      if (typeof path === "string") await addPath(path);
    } catch (error) {
      setFailure(messageOf(error));
    }
  };

  // Opened from the welcome screen's folder row: go straight to the picker.
  // Cancelling it leaves the dialog, so the other ways in are still there.
  const pickedOnOpen = useRef(false);
  useEffect(() => {
    if (start !== "folder" || pickedOnOpen.current || web) return;
    pickedOnOpen.current = true;
    void chooseFolder();
  });

  // A drop anywhere counts while the box is on screen: one that misses the
  // box would otherwise make the window open the file in Wenlan's place.
  const onBox = !showZotero && !showChats && vault === null;
  const dropRef = useRef<(data: DataTransfer) => void>(() => {});
  dropRef.current = (data) => {
    setFailure(null);
    const entries = Array.from(data.items ?? []).filter((item) => item.kind === "file")
      .map((item) => ({ folder: item.webkitGetAsEntry?.()?.isDirectory === true, file: item.getAsFile() }));
    const folder = entries.find((entry) => entry.folder);
    // A window is never told where a dropped folder is, so it could not be kept up with.
    if (folder) setFailure(t("sourceAccess.folderDropped", { name: folder.file?.name ?? t("sourceAccess.folder") }));
    const files = entries.length > 0
      ? entries.flatMap((entry) => (entry.folder || !entry.file ? [] : [entry.file]))
      : Array.from(data.files ?? []);
    if (files.length > 0) void addFiles(files);
    else if (!folder) {
      // Lines that start with # are comments in a list of dropped links.
      submit(data.getData("text/uri-list").replace(/^#.*$/gm, "") || data.getData("text/plain"));
    }
  };
  useEffect(() => {
    if (!onBox) return;
    // Text dragged into the field for a link's text is typing, not adding.
    const typing = (event: DragEvent) => event.target instanceof HTMLTextAreaElement && !event.dataTransfer?.types.includes("Files");
    const over = (event: DragEvent) => {
      if (typing(event)) return;
      event.preventDefault();
      setDragging(true);
    };
    const leave = (event: DragEvent) => { if (!event.relatedTarget) setDragging(false); };
    const drop = (event: DragEvent) => {
      if (typing(event)) return;
      event.preventDefault();
      setDragging(false);
      if (event.dataTransfer) dropRef.current(event.dataTransfer);
    };
    document.addEventListener("dragover", over);
    document.addEventListener("dragleave", leave);
    document.addEventListener("drop", drop);
    return () => {
      document.removeEventListener("dragover", over);
      document.removeEventListener("dragleave", leave);
      document.removeEventListener("drop", drop);
    };
  }, [onBox]);

  const undo = async (row: AddedRow) => {
    setRow(row.id, { state: "working" });
    try {
      await row.undo?.();
      setRows((current) => current.filter((other) => other.id !== row.id));
    } catch {
      setRow(row.id, { state: "failed", detail: t("sourceAccess.undoFailed") });
    }
    refreshSources();
  };
  const disconnect = async (row: AddedRow) => {
    setRow(row.id, { state: "working" });
    try {
      await row.disconnect?.();
      setRow(row.id, { state: "done", detail: t("sourceAccess.disconnected"), disconnect: undefined });
    } catch (error) {
      setRow(row.id, { state: "failed", detail: messageOf(error) });
    }
    refreshSources();
  };
  const saveText = async (row: AddedRow, content: string) => {
    if (!row.link) return;
    // This dialog saved the link just now, so its own copy is what is replaced.
    await ingestWebpage({ url: row.link.url, title: row.link.title, content });
    setRow(row.id, { state: "done", detail: t("sourceAccess.linkOwnText"), link: { ...row.link, content } });
    refreshSources();
  };

  // Closing a panel goes back to the box while it has something to say about
  // what else came in.
  const leavePanel = () => {
    if (rows.length === 0) return onClose();
    setShowZotero(false);
    setVault(null);
    setShowChats(false);
    setShowFullChats(!onQuickChats);
    setChatExport(undefined);
  };
  if (showZotero) return <ZoteroSourceDialog onClose={leavePanel} />;
  if (vault !== null) return <LinkVaultDialog onClose={leavePanel} initialPath={vault} />;
  // Past AI chats: the quick paste comes first, because the full export
  // arrives by email, sometimes a day later. The full history is the link
  // under it. What your AI tools on this computer remember is not added
  // here: it has its own row on Settings → Sources (UX-MEM-9).
  if (showChats) return <SourceDialog title={t("sourceAccess.chatHistory")} onClose={leavePanel}>
    {!showFullChats && onQuickChats ? <>
      <button type="button" className="source-add-option" data-testid="source-chats-quick" onClick={() => { onClose(); onQuickChats(); }}>
        <Lightbulb aria-hidden="true" size={20} weight="regular" data-resource-icon="ai-memory" /><span className="source-add-option-copy"><strong>{t("sourceAccess.chatQuickTitle")}</strong><span>{t("sourceAccess.chatQuickHint")}</span></span>
      </button>
      <p className="source-add-more">
        <button type="button" className="source-add-more-link" data-testid="source-chats-full" onClick={() => setShowFullChats(true)}>
          {t("sourceAccess.chatFullLink")}
        </button>
      </p>
    </> : <>
      {/* The export arrives by email, sometimes much later, so the dialog
          says so up front instead of leaving the user waiting at the drop zone. */}
      <ol className="source-chat-steps">
        <li>
          <span className="source-chat-step-number" aria-hidden="true">1</span>
          <div className="source-chat-step-copy">
            <strong>{t("sourceAccess.chatStepExport")}</strong>
            <dl className="source-chat-export-steps">
              <div><dt>{t("settings.sources.chatgptName")}</dt><dd>{t("settings.sources.chatgptExportSteps")}</dd></div>
              <div><dt>{t("settings.sources.claudeName")}</dt><dd>{t("settings.sources.claudeExportSteps")}</dd></div>
            </dl>
          </div>
        </li>
        <li>
          <span className="source-chat-step-number" aria-hidden="true">2</span>
          <div className="source-chat-step-copy">
            <strong>{t("sourceAccess.chatStepWait")}</strong>
            <span>{t("sourceAccess.chatStepWaitBody")}</span>
          </div>
        </li>
        <li>
          <span className="source-chat-step-number" aria-hidden="true">3</span>
          <div className="source-chat-step-copy">
            <strong>{t("sourceAccess.chatStepDrop")}</strong>
            <span>{t("sourceAccess.chatStepDropBody")}</span>
          </div>
        </li>
      </ol>
      <ImportFlow onLeave={onClose} initial={chatExport} />
    </>}
  </SourceDialog>;
  return <SourceDialog title={title ?? t("sourceAccess.addTitle")} lead={t("sourceAccess.addLead")} onClose={onClose}>
    {!ready && <div role="status"><p>{t("sourceAccess.upgrade")}</p><button className="page-editor-action" type="button" onClick={() => openFile("https://wenlan.app")}>{t("sourceAccess.update")}</button></div>}
    <form className="source-add-box" data-dragging={dragging || undefined} onSubmit={(event) => { event.preventDefault(); submit(text); }}>
      <div className="source-add-entry">
        <input
          data-autofocus
          data-testid="source-add-input"
          type="text"
          value={text}
          aria-label={t("sourceAccess.addPaste")}
          placeholder={t("sourceAccess.addPaste")}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => { setText(event.target.value); setFailure(null); }}
          onPaste={(event) => {
            const files = Array.from(event.clipboardData.files ?? []);
            if (files.length > 0) {
              event.preventDefault();
              setFailure(null);
              void addFiles(files);
              return;
            }
            // A whole link or path is taken at once; anything else is just text.
            const entries = text.trim() ? null : readAddEntries(event.clipboardData.getData("text/plain"));
            if (!entries) return;
            event.preventDefault();
            take(entries);
          }}
        />
        {text.trim() && <button type="submit" className="page-editor-action">{t("sourceAccess.add")}</button>}
      </div>
      <p>
        <Trans
          i18nKey={web ? "sourceAccess.addDropWeb" : "sourceAccess.addDrop"}
          components={{
            files: <button type="button" className="source-add-more-link" data-testid="source-add-files" onClick={() => void chooseFiles()} />,
            folder: <button type="button" className="source-add-more-link" data-testid="source-add-folder" onClick={() => void chooseFolder()} />,
          }}
        />
      </p>
    </form>
    {failure && <p role="alert" className="source-dialog-error source-add-failure">{failure}</p>}
    {(rows.length > 0 || zotero.isSuccess) && <ul className="source-add-rows" aria-live="polite">
      {rows.map((row) => <AddedItem key={row.id} row={row} onUndo={() => void undo(row)} onDisconnect={() => void disconnect(row)} onSaveText={(content) => saveText(row, content)} />)}
      {zotero.isSuccess && <li className="source-add-row">
        <div className="source-add-row-main">
          <div className="source-add-row-copy"><strong>{t("sourceAccess.zotero")}</strong><span>{t("sourceAccess.zoteroFound")}</span></div>
          <button type="button" className="source-add-more-link" aria-label={t("sourceAccess.zoteroHint")} onClick={() => setShowZotero(true)}>{t("sourceAccess.add")}</button>
        </div>
      </li>}
    </ul>}
    <p className="source-add-more">
      <button type="button" className="source-add-more-link" data-testid="source-add-chats" onClick={() => setShowChats(true)}>{t("sourceAccess.addChats")}</button>
      {zotero.isError && <button type="button" className="source-add-more-link" data-testid="source-add-zotero" onClick={() => setShowZotero(true)}>{t("sourceAccess.addZotero")}</button>}
    </p>
  </SourceDialog>;
}

function AddedItem({ row, onUndo, onDisconnect, onSaveText }: { row: AddedRow; onUndo: () => void; onDisconnect: () => void; onSaveText: (content: string) => Promise<void> }) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const save = async () => {
    if (!draft?.trim()) return;
    setSaving(true);
    setFailed(false);
    try {
      await onSaveText(draft);
      setDraft(null);
    } catch {
      setFailed(true);
    } finally {
      setSaving(false);
    }
  };
  return <li className="source-add-row" data-state={row.state} data-testid="source-added-row">
    <div className="source-add-row-main">
      <div className="source-add-row-copy"><strong>{row.name}</strong>{row.detail && <span role={row.state === "failed" ? "alert" : undefined}>{row.detail}</span>}</div>
      {row.state !== "working" && draft === null && <div className="source-add-row-actions">
        {row.link && <button type="button" className="source-add-more-link" onClick={() => setDraft(row.link?.content ?? "")}>{t(row.link.content ? "sourceAccess.linkEditText" : "sourceAccess.linkAddText")}</button>}
        {row.undo && <button type="button" className="source-add-more-link" onClick={onUndo}>{t("sourceAccess.undo")}</button>}
        {row.disconnect && <button type="button" className="source-add-more-link" onClick={onDisconnect}>{t("sourceAccess.disconnect")}</button>}
      </div>}
    </div>
    {draft !== null && <div className="source-add-row-text" data-own-escape onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); setDraft(null); } }}>
      <textarea autoFocus aria-label={t("sourceAccess.content")} value={draft} onChange={(event) => setDraft(event.target.value)} />
      {failed && <p role="alert" className="source-dialog-error">{t("sourceAccess.saveFailed")}</p>}
      <div className="source-dialog-actions">
        <button type="button" className="page-editor-action" onClick={() => setDraft(null)}>{t("sourceAccess.cancel")}</button>
        <button type="button" className="page-editor-action" disabled={saving || !draft.trim()} onClick={() => void save()}>{t(saving ? "sourceAccess.saving" : "sourceAccess.linkSaveText")}</button>
      </div>
    </div>}
  </li>;
}

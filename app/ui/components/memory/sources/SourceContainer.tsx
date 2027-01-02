// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { joinChunks } from "../../../lib/joinChunks";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CaretRight, ArrowLeft, ArrowClockwise } from "@phosphor-icons/react";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  listIndexedFiles,
  listRegisteredSources,
  listUnreadableFiles,
  PAGE_WAITS_FOR_MODEL,
  openFile,
  getChunks,
  readSourceDir,
  readSourceText,
  removeSource,
  setSourceFollowChanges,
  sourceFollowsChanges,
  syncRegisteredSource,
  type IndexedFileInfo,
  type NoteProposal,
  type RegisteredSource,
  type SourceDirEntry,
} from "../../../lib/tauri";
import type { AssetLens } from "../../../lib/assetLens";
import { DetailInfoContent } from "../DetailLayout";
import { confirmAction } from "../../../lib/confirmAction";
import { CollectionFrame } from "../CollectionLayout";
import { InfoToggle } from "../page/InfoToggle";
import { Toggle } from "../settings/primitives";
import PageInfoDrawer from "../page/PageInfoDrawer";
import { useDetailInfoOpen } from "../useDetailInfoOpen";
import { SourceDocumentLayout } from "./SourceDocumentReader";
import SourceDocumentContent from "./SourceDocumentContent";
import { foldNoteSections, indexedFileKey, normalizeSourcePath } from "./sourceFileKind";
import { isWebBuild } from "../../../web/runtime";
import { getSourceAppFromUrl, getSourcePresentation, isNoteApp } from "./sourcePresentation";
import { SourceCollection, SourceCollectionBreadcrumbs, SourceCollectionToolbar, type SourceCollectionItem } from "./SourceCollection";
import { SourceTypeIcon } from "./SourceTypeIcon";
import { VaultPagesFolder } from "./VaultPagesFolder";
import { FilesNotRead, rememberSync } from "./FilesNotRead";
import { FolderImportOrganize } from "./FolderImportOrganize";
import type { SourceLibraryFilter } from "./SourceLibrary";
import { NoteAiChangesSection, NoteProposalNotice, VaultSuggestions, inPagesFolder, usePagesFolder } from "./VaultNotes";
import "./SourceContainer.css";

export interface SourceContainerLocation {
  sourceId: string;
  path: string;
  /** A note in that folder to open right away, by file name. */
  file?: string;
}

interface Props {
  location: SourceContainerLocation;
  search: string;
  filter: SourceLibraryFilter;
  lens: AssetLens;
  onSearchChange: (value: string) => void;
  onFilterChange: (value: SourceLibraryFilter) => void;
  onLensChange: (value: AssetLens) => void;
  onClearFilters: () => void;
  onNavigate: (location: SourceContainerLocation | null) => void;
  onAdd: () => void;
  onOpenDocument: (file: IndexedFileInfo) => void;
}

const supportedText = new Set(["md", "markdown", "mdx", "txt", "text"]);

const normalized = normalizeSourcePath;
function basename(path: string) { return normalized(path).split("/").pop() || path; }
function extension(name: string) { return name.toLowerCase().split(".").pop() ?? ""; }
function childPath(parent: string, name: string) { return `${normalized(parent)}/${name}`; }
function documentTitle(name: string) { return name.replace(/\.[^.]+$/, ""); }
function statusLabel(source: RegisteredSource, t: TFunction) {
  if (source.status === "Paused") return t("sourceContainer.paused");
  if (typeof source.status === "object" && "Unavailable" in source.status) return t("sourceContainer.unavailable");
  if (typeof source.status === "object" && "Error" in source.status) return t("sourceContainer.syncError");
  return source.last_sync === null ? t("sourceContainer.notChecked") : t("sourceContainer.active");
}

function formattedDate(ts: number | null, language: string, missing: string) {
  if (!ts) return missing;
  return new Intl.DateTimeFormat(language, { dateStyle: "medium", timeStyle: "short" }).format(new Date(ts * 1000));
}

function SourceContainerInfo({ source, refreshing, onRefresh, onRemoved, canRemove = true, heading, children }: { source: RegisteredSource; refreshing: boolean; onRefresh: () => void; onRemoved: () => void; canRemove?: boolean; heading?: string; children?: ReactNode }) {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const following = sourceFollowsChanges(source);
  const followMutation = useMutation({
    mutationFn: (followChanges: boolean) => setSourceFollowChanges(source.id, followChanges),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["registeredSources"] }),
    onError: (error) => {
      console.warn("[sources] follow toggle failed", error);
      toast(t("sourceContainer.followFailed"));
    },
  });
  const remove = async () => {
    const name = source.display_name || basename(source.path);
    if (!await confirmAction(t("sourceAccess.removeConfirm", { name }), { confirm: t("sourceAccess.removePage"), cancel: t("common.cancel") })) return;
    try {
      await removeSource(source.id);
      await queryClient.invalidateQueries({ queryKey: ["registeredSources"] });
      onRemoved();
    } catch (error) {
      console.warn("[sources] remove failed", error);
      toast(t("sourceAccess.removeFailed"));
    }
  };
  return <>
    <section>
      <h3 className="note-info-section-heading">{heading ?? t("sourceAccess.details")}</h3>
      <dl className="source-info-metadata">
        <div><dt>{t("sourceContainer.sourceType")}</dt><dd>{source.source_type === "obsidian" ? t("sourceContainer.obsidianVault") : source.source_type === "logseq" ? t("sourceContainer.logseqGraph") : source.is_file ? t("sourceContainer.fileType") : t("sourceLibrary.folder")}</dd></div>
        <div><dt>{t("sourceContainer.originalPath")}</dt><dd className="source-container-path">{source.path}</dd></div>
        <div><dt>{t("sourceAccess.status")}</dt><dd>{statusLabel(source, t)}</dd></div>
        <div><dt>{t("sourceContainer.lastChecked")}</dt><dd>{formattedDate(source.last_sync, i18n.language, t("sourceContainer.notChecked"))}</dd></div>
        <div><dt>{t("sourceContainer.files")}</dt><dd>{source.file_count.toLocaleString()}</dd></div>
        <div><dt>{t("sourceContainer.memories")}</dt><dd>{source.memory_count.toLocaleString()}</dd></div>
        {(source.last_sync_errors ?? 0) > 0 && <div><dt>{t("sourceContainer.syncErrors")}</dt><dd>{source.last_sync_errors!.toLocaleString()}</dd></div>}
      </dl>
    </section>
    {source.source_type === "obsidian" && <VaultPagesFolder source={source} />}
    <>
      <div className="source-follow-row">
        <span>{t("sourceContainer.followChanges")}</span>
        <Toggle enabled={following} onToggle={() => followMutation.mutate(!following)}
          valueUnknown={followMutation.isPending} unknownState="saving"
          aria-label={t("sourceContainer.followChanges")} />
      </div>
      <p>{t(following ? (source.is_file ? "sourceContainer.fileChecks" : "sourceContainer.folderChecks") : "sourceContainer.importedOnce")}</p>
    </>
    <p>{t(source.source_type === "obsidian" ? "sourceContainer.vaultWrites" : "sourceContainer.oneWay")}</p>
    {children}
    <button className="collection-control source-container-refresh" type="button" disabled={refreshing} onClick={onRefresh}>
      <ArrowClockwise size={16} aria-hidden="true" />{refreshing ? t("sourceContainer.refreshing") : t("sourceContainer.refresh")}
    </button>
    <FilesNotRead source={source} />
    {canRemove && <button className="collection-control source-container-remove" type="button" onClick={() => void remove()}>{t("sourceAccess.removePage")}</button>}
  </>;
}

export default function SourceContainer({ location, search, filter, lens, onSearchChange, onFilterChange, onLensChange, onClearFilters, onNavigate, onAdd, onOpenDocument }: Props) {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const [selectedFile, setSelectedFile] = useState<SourceDirEntry | null>(location.file ? { name: location.file, isDirectory: false } : null);
  useEffect(() => {
    if (location.file) setSelectedFile({ name: location.file, isDirectory: false });
  }, [location.sourceId, location.path, location.file]);
  const sourcesQuery = useQuery({ queryKey: ["registeredSources"], queryFn: listRegisteredSources });
  const filesQuery = useQuery({ queryKey: ["indexedFiles"], queryFn: () => listIndexedFiles(), refetchInterval: 5000 });
  const source = sourcesQuery.data?.find((item) => item.id === location.sourceId);
  const web = isWebBuild();
  const isFileSource = !!source?.is_file;
  // The web build cannot read folders on the computer; it lists what Wenlan indexed.
  const dirQuery = useQuery({
    queryKey: ["sourceDir", location.path],
    queryFn: () => readSourceDir(location.path),
    enabled: !!source && !web && !isFileSource,
  });
  // Files Wenlan tried and could not read (a scan with no text, a corrupt
  // Word file) say so, instead of looking like they are still being indexed.
  const unreadableQuery = useQuery({
    queryKey: ["unreadableFiles", location.sourceId],
    queryFn: () => listUnreadableFiles(location.sourceId),
    enabled: !!source,
    refetchInterval: 10_000,
  });
  const unreadable = useMemo(() => new Map((unreadableQuery.data ?? []).map((file) => [normalized(file.path), file.reason])), [unreadableQuery.data]);
  const unreadableText = (path: string, indexed: boolean) => {
    const reason = unreadable.get(normalized(path));
    if (reason === undefined) return null;
    if (reason === PAGE_WAITS_FOR_MODEL) return t("sourceAccess.pageWaitsForModel");
    return t(indexed ? "sourceAccess.keptLastText" : "sourceAccess.unreadable");
  };
  const infoState = useDetailInfoOpen(`source-container:${location.sourceId}`);
  const pagesFolder = usePagesFolder(source?.source_type === "obsidian");
  const infoToggleRef = useRef<HTMLButtonElement>(null);
  const refreshMutation = useMutation({
    mutationFn: () => syncRegisteredSource(location.sourceId),
    onSuccess: async (stats) => {
      rememberSync(queryClient, location.sourceId, stats);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["registeredSources"] }),
        queryClient.invalidateQueries({ queryKey: ["indexedFiles"] }),
        queryClient.invalidateQueries({ queryKey: ["sourceDir"] }),
      ]);
    },
    onError: (error) => {
      console.warn("[sources] refresh failed", error);
      toast(t("sourceContainer.refreshFailed"));
      return queryClient.invalidateQueries({ queryKey: ["registeredSources"] });
    },
  });

  const indexedByPath = useMemo(() => {
    const result = new Map<string, IndexedFileInfo>();
    for (const file of foldNoteSections(filesQuery.data ?? [])) result.set(normalizeSourcePath(file.source_id), file);
    return result;
  }, [filesQuery.data]);
  // The stored ids behind each indexed file, in reading order (a note kept as several rows).
  const indexedIds = useMemo(() => {
    const result = new Map<string, string[]>();
    for (const file of filesQuery.data ?? []) {
      const key = normalizeSourcePath((file.source === "obsidian" || isNoteApp(file.source_agent))
        ? file.source_id.replace(/::\d+$/, "") : file.source_id);
      result.set(key, [...(result.get(key) ?? []), file.source_id]);
    }
    for (const ids of result.values()) ids.sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
    return result;
  }, [filesQuery.data]);
  // Web build: this folder's files and subfolders, read from what is indexed under it.
  const indexedEntries = useMemo<SourceDirEntry[]>(() => {
    if (!web || !source) return [];
    const prefix = `${normalized(source.id)}::${normalized(location.path)}/`;
    const found = new Map<string, SourceDirEntry>();
    for (const key of indexedByPath.keys()) {
      if (!key.startsWith(prefix)) continue;
      const [name, ...rest] = key.slice(prefix.length).split("/");
      if (name && !found.has(name)) found.set(name, { name, isDirectory: rest.length > 0 });
    }
    return [...found.values()];
  }, [web, source, location.path, indexedByPath]);
  const entries = useMemo(() => [...(web ? indexedEntries : dirQuery.data ?? [])].sort((a, b) => {
    if (a.isDirectory !== b.isDirectory) return a.isDirectory ? -1 : 1;
    return a.name.localeCompare(b.name);
  }), [web, indexedEntries, dirQuery.data]);
  const needle = search.trim().toLocaleLowerCase();
  const items: SourceCollectionItem[] = entries.filter((entry) => {
    const file = !entry.isDirectory ? indexedByPath.get(indexedFileKey(location.sourceId, childPath(location.path, entry.name))) : undefined;
    const isLink = file?.source === "webpage";
    const app = isLink && file ? getSourceAppFromUrl(file.url ?? file.source_id) : null;
    return (filter === "all" || (filter === "folders" ? entry.isDirectory : filter === "links" ? isLink && !app
      : filter === "files" ? !entry.isDirectory && !isLink : app === filter)) &&
      entry.name.toLocaleLowerCase().includes(needle);
  }).map((entry) => {
    const path = childPath(location.path, entry.name);
    const indexed = indexedByPath.get(indexedFileKey(location.sourceId, path));
    const presentation = getSourcePresentation(indexed ?? { source: "file", source_id: path, title: entry.name }, { document: t("sourceLibrary.document"), webExcerpt: t("sourceLibrary.webExcerpt"), language: i18n.language });
    const kind = entry.isDirectory ? "folder" : presentation.iconKind;
    return {
      id: path,
      title: entry.name,
      metadata: entry.isDirectory ? t("sourceLibrary.folder")
        : unreadableText(path, !!indexed) ?? presentation.format,
      kind,
      onSelect: () => {
        if (entry.isDirectory) {
          setSelectedFile(null);
          onNavigate({ sourceId: location.sourceId, path });
        } else if (supportedText.has(extension(entry.name))) {
          setSelectedFile(entry);
        } else if (indexed) {
          onOpenDocument(indexed);
        } else {
          void openFile(path).catch((error) => {
            console.warn("[sources] open file failed", error);
            toast(t("sourceAccess.openFileFailed"));
          });
        }
      },
    };
  });

  const pathParts = normalized(location.path).split("/").filter(Boolean);
  const rootParts = normalized(source?.path ?? "").split("/").filter(Boolean);
  const crumbs = pathParts.slice(rootParts.length);
  const rootName = basename(source?.path ?? "");
  const dirPending = !isFileSource && (web ? filesQuery.isPending : dirQuery.isPending);
  const folderReadFailed = !web && !isFileSource && dirQuery.isError;
  const fileSourceEntry: SourceDirEntry | null = isFileSource && source ? { name: basename(source.path), isDirectory: false } : null;
  const openFileEntry = selectedFile ?? fileSourceEntry;
  const selectedPath = openFileEntry ? (isFileSource && source ? normalized(source.path) : childPath(location.path, openFileEntry.name)) : "";
  const selectedIndexed = openFileEntry ? indexedByPath.get(indexedFileKey(location.sourceId, selectedPath)) : undefined;
  const localFile: IndexedFileInfo | null = openFileEntry ? (selectedIndexed ? { ...selectedIndexed, title: openFileEntry.name } : {
    source: "file", source_agent: source?.source_type ?? "folder", source_id: selectedPath,
    title: openFileEntry.name, chunk_count: 0, last_modified: 0,
  }) : null;
  // The web build cannot open the file on the computer: it shows the indexed passages.
  const textQuery = useQuery({
    queryKey: [web ? "indexedFileText" : "fileText", selectedPath],
    queryFn: web ? async () => {
      const chunks = await Promise.all((indexedIds.get(indexedFileKey(location.sourceId, selectedPath)) ?? []).map((id) => getChunks("memory", id)));
      return joinChunks(chunks.flat().sort((a, b) => a.chunk_index - b.chunk_index).map((chunk) => chunk.content));
    } : () => readSourceText(selectedPath),
    enabled: !!openFileEntry && (!web || !!selectedIndexed),
    retry: false,
  });

  // The person's own Markdown notes in a vault, not Wenlan's pages kept there.
  const isNote = !!source && source.source_type === "obsidian" && !!selectedFile
    && /\.(md|markdown)$/i.test(selectedFile.name) && !inPagesFolder(selectedPath, pagesFolder);
  const atRoot = !!source && normalized(location.path) === normalized(source.path);
  const openSuggestion = (proposal: NoteProposal) => {
    if (!source) return;
    const parts = proposal.path.split("/");
    const name = parts.pop() ?? proposal.path;
    onNavigate({ sourceId: source.id, path: [normalized(source.path), ...parts].join("/") });
    setSelectedFile({ name, isDirectory: false });
  };

  if (!source && sourcesQuery.isPending) return <section className="source-container-workspace"><p role="status">{t("sourceContainer.loading")}</p></section>;
  if (!source && sourcesQuery.isError) return <section className="source-container-workspace"><div role="alert">{t("sourceLibrary.folderError")} <button type="button" onClick={() => void sourcesQuery.refetch()}>{t("sourceLibrary.retryFolders")}</button></div></section>;
  if (!source) return <section className="source-container-workspace"><div role="alert">{t("sourceLibrary.folderError")} <button type="button" onClick={() => onNavigate(null)}>{t("sourceContainer.root")}</button></div></section>;

  if (openFileEntry && localFile) return <div className="source-container-workspace source-container-reader">
    <SourceDocumentLayout file={localFile} onDeleted={() => isFileSource ? onNavigate(null) : setSelectedFile(null)} breadcrumbs={<SourceCollectionBreadcrumbs>
      <button className="source-container-back" type="button" onClick={() => isFileSource ? onNavigate(null) : setSelectedFile(null)}><ArrowLeft size={14} aria-hidden="true" />{t(isFileSource ? "sourceContainer.root" : "sourceContainer.backToFolder")}</button>
    </SourceCollectionBreadcrumbs>} content={<div className="source-container-file-content">
      {isNote && <NoteProposalNotice source={source} path={selectedPath} />}
      {textQuery.isLoading && <p role="status">{t("sourceAccess.previewLoading")}</p>}
      {textQuery.isError && <div role="alert"><p>{t("sourceContainer.fileReadError")}</p><button type="button" className="page-editor-action" onClick={() => void textQuery.refetch()}>{t("sourceContainer.retryFile")}</button></div>}
      {!textQuery.isLoading && !textQuery.isError && textQuery.data?.trim()
        ? <SourceDocumentContent content={textQuery.data} title={documentTitle(localFile.title)} />
        : !textQuery.isLoading && !textQuery.isError && <p>{t("sourceAccess.noPreview")}</p>}
    </div>} infoContent={<><section>
      <h3 className="note-info-section-heading">{t("sourceAccess.index")}</h3>
      <dl className="source-info-metadata">
        <div><dt>{t("sourceAccess.status")}</dt><dd>{unreadableText(selectedPath, !!selectedIndexed) ?? t(selectedIndexed ? "sourceAccess.inLibrary" : "sourceAccess.indexing")}</dd></div>
        {selectedIndexed && <div><dt>{t("sourceAccess.indexedAs")}</dt><dd>{t(selectedIndexed.chunk_count === 1 ? "sourceAccess.onePassage" : "sourceAccess.passages", { count: selectedIndexed.chunk_count })}</dd></div>}
        <div><dt>{t("sourceAccess.localFile")}</dt><dd className="source-container-path">{selectedPath}</dd></div>
      </dl>
    </section>{isNote && <NoteAiChangesSection source={source} path={selectedPath} kind="note" />}<SourceContainerInfo source={source} canRemove={isFileSource} onRemoved={() => onNavigate(null)} heading={t("sourceContainer.connection")} refreshing={refreshMutation.isPending} onRefresh={() => refreshMutation.mutate()} /></>} />
  </div>;

  return <section className={`source-container-workspace document-context-host${infoState.open ? " document-context-open" : ""}`}>
    <main className="source-container-main">
      <CollectionFrame className="source-container-collection">
        <SourceCollectionBreadcrumbs>
          <button type="button" onClick={() => onNavigate(null)}>{t("sourceContainer.root")}</button><CaretRight size={14} aria-hidden="true" />
          {isNoteApp(source.source_type) && <SourceTypeIcon kind={source.source_type} size={16} />}
          <button type="button" onClick={() => onNavigate({ sourceId: source.id, path: source.path })} aria-current={location.path === source.path ? "page" : undefined}>{rootName}</button>
          {crumbs.map((part, index) => <span className="source-container-crumb" key={`${index}:${part}`}>
            <CaretRight size={14} aria-hidden="true" />
            {index === crumbs.length - 1 ? <span aria-current="page">{part}</span> : <button type="button" onClick={() => onNavigate({ sourceId: source.id, path: `${normalized(source.path)}/${crumbs.slice(0, index + 1).join("/")}` })}>{part}</button>}
          </span>)}
        </SourceCollectionBreadcrumbs>
        <SourceCollectionToolbar search={search} filter={filter} lens={lens} onSearchChange={onSearchChange} onFilterChange={onFilterChange}
          onLensChange={onLensChange} onAdd={onAdd} trailing={<InfoToggle ref={infoToggleRef} open={infoState.open} onClick={infoState.toggle} />} />
        <FolderImportOrganize sourceId={source.id} className="source-folder-finish" />
        <div className="source-container-notices">
          {dirPending && <p role="status">{t("sourceContainer.loading")}</p>}
          {folderReadFailed && <div role="alert"><span>{t("sourceContainer.folderReadError")}</span><button type="button" onClick={() => void dirQuery.refetch()}>{t("sourceContainer.retryFolder")}</button></div>}
          {filesQuery.isError && <div role="alert"><span>{t("sourceLibrary.documentError")}</span><button type="button" onClick={() => void filesQuery.refetch()}>{t("sourceLibrary.retryDocuments")}</button></div>}
        </div>
        {!dirPending && !folderReadFailed && items.length > 0 && <SourceCollection items={items} lens={lens} label={t("sourceContainer.containerList")} />}
        {!dirPending && !folderReadFailed && items.length === 0 && <div className="source-container-empty">
          <SourceTypeIcon kind="folder" size={28} /><p>{t(entries.length > 0 ? "sourceLibrary.noMatches" : "sourceContainer.empty")}</p>
          {entries.length > 0 && <button className="collection-control" type="button" onClick={onClearFilters}>{t("sourceLibrary.clearFilters")}</button>}
        </div>}
      </CollectionFrame>
    </main>
    <PageInfoDrawer docked inspector focusOnOpen={false} returnFocusRef={infoToggleRef}
      open={infoState.open} onClose={() => infoState.setOpen(false)} title={t("knowledgeContext.memoryPanel")} closeLabel={t("common.close")}>
      <DetailInfoContent className="source-container-info">
        <SourceContainerInfo source={source} canRemove={atRoot} onRemoved={() => onNavigate(null)} refreshing={refreshMutation.isPending} onRefresh={() => refreshMutation.mutate()}>
          {source.source_type === "obsidian" && !inPagesFolder(location.path, pagesFolder) && <>
            <VaultSuggestions source={source} onOpen={openSuggestion} />
            <NoteAiChangesSection source={source} path={location.path} kind={atRoot ? "vault" : "folder"} />
          </>}
        </SourceContainerInfo>
      </DetailInfoContent>
    </PageInfoDrawer>
  </section>;
}

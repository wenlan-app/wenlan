// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { readPreference, writePreference } from "../../../lib/preferenceStorage";
import { DEFAULT_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH } from "../navigation/navigationPreferences";
import "../navigation/sidebar-resize-handle.css";

const FOLDER_COLUMN_KEY = "wenlan-folder-column-width-v1";
const KEYBOARD_STEP = 20;

/** The folder column runs from as narrow to as wide as the sidebar beside it. */
export function clampFolderColumnWidth(width: number): number {
  return Math.round(Math.min(MAX_SIDEBAR_WIDTH, Math.max(MIN_SIDEBAR_WIDTH, width)));
}

function readFolderColumnWidth(): number {
  const stored = Number(readPreference(FOLDER_COLUMN_KEY));
  return stored ? clampFolderColumnWidth(stored) : DEFAULT_SIDEBAR_WIDTH;
}

/** The column's width on this computer, kept once a drag or key sets it. */
export function useFolderColumnWidth() {
  const [width, setWidth] = useState(readFolderColumnWidth);
  return {
    width,
    preview: setWidth,
    commit: (next: number) => { setWidth(next); writePreference(FOLDER_COLUMN_KEY, String(next)); },
  };
}

export function FolderColumnResizeHandle({ width, onPreview, onCommit }: {
  readonly width: number;
  readonly onPreview: (width: number) => void;
  readonly onCommit: (width: number) => void;
}) {
  const { t } = useTranslation();
  const gesture = useRef<{ pointerId: number; startX: number; startWidth: number } | null>(null);
  const handleRef = useRef<HTMLDivElement>(null);
  const finish = () => {
    gesture.current = null;
    handleRef.current?.classList.remove("is-resizing");
    document.body.classList.remove("sidebar-resize-active");
  };
  const cancel = () => {
    if (!gesture.current) return;
    onPreview(gesture.current.startWidth);
    finish();
  };
  useEffect(() => () => { if (gesture.current) finish(); }, []);
  const widthAt = (clientX: number) => clampFolderColumnWidth(gesture.current!.startWidth + clientX - gesture.current!.startX);
  return <div className="wiki-folder-resize"><div
    ref={handleRef}
    className="sidebar-resize-handle"
    role="separator"
    tabIndex={0}
    aria-orientation="vertical"
    aria-label={t("pages.folders.resizeColumn")}
    aria-valuemin={MIN_SIDEBAR_WIDTH}
    aria-valuemax={MAX_SIDEBAR_WIDTH}
    aria-valuenow={width}
    onPointerDown={event => {
      if (event.button !== 0 || event.pointerType === "touch") return;
      event.preventDefault();
      event.currentTarget.setPointerCapture?.(event.pointerId);
      gesture.current = { pointerId: event.pointerId, startX: event.clientX, startWidth: width };
      event.currentTarget.classList.add("is-resizing");
      document.body.classList.add("sidebar-resize-active");
    }}
    onPointerMove={event => { if (gesture.current?.pointerId === event.pointerId) onPreview(widthAt(event.clientX)); }}
    onPointerUp={event => {
      if (gesture.current?.pointerId !== event.pointerId) return;
      onCommit(widthAt(event.clientX));
      finish();
    }}
    onPointerCancel={cancel}
    onLostPointerCapture={cancel}
    onKeyDown={event => {
      if (event.key === "Escape" && gesture.current) { event.preventDefault(); event.stopPropagation(); cancel(); return; }
      const next = event.key === "ArrowRight" ? width + KEYBOARD_STEP
        : event.key === "ArrowLeft" ? width - KEYBOARD_STEP
        : event.key === "Home" ? MIN_SIDEBAR_WIDTH
        : event.key === "End" ? MAX_SIDEBAR_WIDTH : null;
      if (next === null || gesture.current) return;
      event.preventDefault();
      onCommit(clampFolderColumnWidth(next));
    }}
  /></div>;
}

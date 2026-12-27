// SPDX-License-Identifier: AGPL-3.0-only
type EditorModule = typeof import("./CodeMirrorMarkdownEditor");

let loaded: EditorModule | null = null;

export function loadCodeMirrorEditor(): Promise<EditorModule> {
  return import("./CodeMirrorMarkdownEditor").then((module) => (loaded = module));
}

/** The editor when it has already loaded, so a page can draw it at once. */
export function loadedCodeMirrorEditor(): EditorModule | null {
  return loaded;
}

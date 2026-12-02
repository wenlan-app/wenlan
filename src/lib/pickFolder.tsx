// SPDX-License-Identifier: AGPL-3.0-only
// One way to choose a folder, in the app and in the owner's web build.
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { createRoot } from "react-dom/client";
import { FolderPathDialog } from "../components/FolderPathDialog";
import { isWebBuild } from "../web/runtime";
import { isTeamMemberMode } from "../web/team";

export interface PickFolderOptions {
  readonly title?: string;
  readonly defaultPath?: string;
}

/**
 * Ask for one folder; the full path, or null when the person cancels.
 *
 * The app opens the system folder dialog. A browser cannot, so the owner's
 * web build opens a small dialog to type the path in, checked by the daemon
 * as it is typed. A team member's browser never chooses a folder on the
 * team's computer: it gets null.
 */
export async function pickFolder(options: PickFolderOptions = {}): Promise<string | null> {
  if (!isWebBuild()) {
    const chosen = await openDialog({
      directory: true,
      multiple: false,
      ...(options.title !== undefined ? { title: options.title } : {}),
      ...(options.defaultPath !== undefined ? { defaultPath: options.defaultPath } : {}),
    });
    return typeof chosen === "string" ? chosen : null;
  }
  if (isTeamMemberMode()) return null;
  return typePath(options);
}

function typePath({ title, defaultPath }: PickFolderOptions): Promise<string | null> {
  return new Promise((resolve) => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const done = (path: string | null) => {
      root.unmount();
      container.remove();
      resolve(path);
    };
    root.render(<FolderPathDialog title={title} defaultPath={defaultPath} onDone={done} />);
  });
}

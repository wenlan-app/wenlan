// SPDX-License-Identifier: AGPL-3.0-only
import GithubFolders from "./GithubFolders";
import LibrarySyncSettings from "./LibrarySyncSettings";

/** Keeping one library in step across the person's computers and their phone's
 *  AI, and notes folders the same as their GitHub repositories. */
export default function SyncSection() {
  return (
    <>
      <LibrarySyncSettings />
      <GithubFolders />
    </>
  );
}

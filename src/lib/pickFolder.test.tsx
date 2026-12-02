// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { open } from "@tauri-apps/plugin-dialog";
import { i18n } from "../i18n";
import { checkFolder } from "./tauri";
import { pickFolder } from "./pickFolder";

vi.mock("./tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./tauri")>()),
  checkFolder: vi.fn(),
}));

beforeEach(async () => {
  await i18n.changeLanguage("en");
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
});

afterEach(() => {
  vi.clearAllMocks();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

describe("pickFolder in the app", () => {
  it("opens the system folder dialog exactly as before", async () => {
    vi.mocked(open).mockResolvedValue("/Users/me/Drive");
    await expect(pickFolder()).resolves.toBe("/Users/me/Drive");
    expect(open).toHaveBeenCalledWith({ directory: true, multiple: false });

    vi.mocked(open).mockResolvedValue("/Users/me/Out");
    await expect(pickFolder({ title: "Export", defaultPath: "/Users/me" })).resolves.toBe("/Users/me/Out");
    expect(open).toHaveBeenLastCalledWith({ directory: true, multiple: false, title: "Export", defaultPath: "/Users/me" });
    expect(checkFolder).not.toHaveBeenCalled();
  });

  it("answers null when the dialog is cancelled", async () => {
    vi.mocked(open).mockResolvedValue(null);
    await expect(pickFolder()).resolves.toBeNull();
  });
});

describe("pickFolder on the owner's web build", () => {
  beforeEach(() => vi.stubGlobal("__WENLAN_WEB__", true));

  it("checks the typed path as it is typed and gives back the full path", async () => {
    vi.mocked(checkFolder).mockImplementation(async (path: string) => {
      if (path === "~/notes.md") return { exists: true, is_dir: false, path: "/Users/me/notes.md", readable: true };
      if (path === "~/Drive") return { exists: true, is_dir: true, path: "/Users/me/Drive", readable: true };
      return { exists: false, is_dir: false, path: null, readable: false };
    });
    const picked = pickFolder({ title: "Pick the sync folder", defaultPath: "~/nope" });
    expect(await screen.findByRole("heading", { name: "Pick the sync folder" })).toBeInTheDocument();
    const field = screen.getByLabelText("Folder path");
    expect(field).toHaveValue("~/nope");
    expect(await screen.findByText("No folder at this path")).toBeInTheDocument();
    const choose = screen.getByRole("button", { name: "Choose" });
    expect(choose).toBeDisabled();

    await userEvent.clear(field);
    await userEvent.type(field, "~/notes.md");
    expect(await screen.findByText("That's a file, not a folder")).toBeInTheDocument();
    expect(choose).toBeDisabled();

    await userEvent.clear(field);
    await userEvent.type(field, "~/Drive");
    await waitFor(() => expect(choose).toBeEnabled());
    await userEvent.click(choose);
    await expect(picked).resolves.toBe("/Users/me/Drive");
    expect(screen.queryByLabelText("Folder path")).not.toBeInTheDocument();
    expect(open).not.toHaveBeenCalled();
  });

  it("says a part path needs to be full without asking the daemon", async () => {
    const picked = pickFolder();
    await userEvent.type(await screen.findByLabelText("Folder path"), "Documents");
    expect(await screen.findByText("Type the full path, starting with / or ~.")).toBeInTheDocument();
    expect(checkFolder).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await expect(picked).resolves.toBeNull();
  });

  it("says a check failed in the person's own words and answers null on Cancel", async () => {
    vi.mocked(checkFolder).mockRejectedValue(new Error(JSON.stringify({ error: "That folder did not answer." })));
    const picked = pickFolder();
    await userEvent.type(await screen.findByLabelText("Folder path"), "/x");
    expect(await screen.findByText("Couldn't check this path. If it's on a cloud or network drive, check that it's connected.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await expect(picked).resolves.toBeNull();
  });

  it("gives a team member's browser no folder", async () => {
    window.history.replaceState(null, "", "/app");
    await expect(pickFolder()).resolves.toBeNull();
    expect(screen.queryByLabelText("Folder path")).not.toBeInTheDocument();
  });
});

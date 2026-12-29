// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import { githubSignIn, githubSignInCheck, githubSignInStart, wenlanAccount, type GithubSignIn } from "../../lib/tauri";
import { setUpdateNotice } from "../../lib/serviceNotices";
import { AccountRow } from "./AccountRow";

vi.mock("../../lib/tauri", () => ({
  clipboardWrite: vi.fn(),
  daemonErrorMessage: () => null,
  githubSignIn: vi.fn(),
  githubSignInCheck: vi.fn(),
  githubSignInStart: vi.fn(),
  libraryOnGithub: vi.fn(() => Promise.resolve({ create: "", allow: "", suggested: "alex/wenlan" })),
  wenlanAccount: vi.fn(() => Promise.resolve({ state: "signed_out", sign_ins: [], computers: [] })),
}));

const ALEX: GithubSignIn = { state: "signed_in", login: "alex", name: "Alex Kim", picture: "data:image/png;base64,AA==" };

function show(signIn: GithubSignIn | Error, compact = false) {
  if (signIn instanceof Error) vi.mocked(githubSignIn).mockRejectedValue(signIn);
  else vi.mocked(githubSignIn).mockResolvedValue(signIn);
  const onOpenSettings = vi.fn();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = render(<QueryClientProvider client={client}><AccountRow compact={compact} onOpenSettings={onOpenSettings} /></QueryClientProvider>);
  return { ...view, onOpenSettings };
}

beforeEach(async () => {
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
  await i18n.changeLanguage("en");
});
afterEach(() => {
  setUpdateNotice(null);
  vi.clearAllMocks();
});

describe("the row at the bottom of the sidebar", () => {
  it("UX-SIGN-11 ux_sign_11_signed_out_one_click_signs_in_and_the_gear_opens_settings", async () => {
    const { onOpenSettings } = show({ state: "signed_out" });
    await userEvent.click(await screen.findByRole("button", { name: "Sign in" }));
    expect(within(screen.getByRole("dialog")).getByRole("heading", { name: "Sign in to Wenlan" })).toBeVisible();
    // Closed without signing in: nothing else opens.
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onOpenSettings).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(onOpenSettings).toHaveBeenCalledWith("general");
  });

  it.each([false, true])("UX-SIGN-17 ux_sign_17_nobody_is_asked_to_sign_in_before_accounts_work (compact: %s)", async (compact) => {
    vi.mocked(wenlanAccount).mockResolvedValueOnce({ state: "off", sign_ins: [], computers: [] });
    const { onOpenSettings } = show({ state: "signed_out" }, compact);
    await waitFor(() => expect(wenlanAccount).toHaveBeenCalled());
    await act(async () => {});
    expect(screen.getAllByRole("button")).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(onOpenSettings).toHaveBeenCalledWith("general");
  });

  it("UX-SIGN-17: whoever is signed in here already keeps their row", async () => {
    vi.mocked(wenlanAccount).mockResolvedValueOnce({ state: "off", sign_ins: [], computers: [] });
    show(ALEX);
    expect(await screen.findByText("Alex Kim")).toBeVisible();
  });

  it.each([false, true])("UX-SIGN-11 ux_sign_11_signed_in_the_whole_row_opens_the_account (compact: %s)", async (compact) => {
    const { container, onOpenSettings } = show(ALEX, compact);
    await userEvent.click(await screen.findByRole("button", { name: "Alex Kim, account and settings" }));
    expect(onOpenSettings).toHaveBeenCalledWith("account");
    expect(screen.getAllByRole("button")).toHaveLength(1);
    expect(container.querySelector("img")).toHaveAttribute("src", ALEX.picture);
    expect(screen.queryByText("Alex Kim") !== null).toBe(!compact);
  });

  it("UX-SIGN-11: the box goes on to the library after the row has a name, and leads to the account", async () => {
    const { onOpenSettings } = show({ state: "signed_out" });
    const code: GithubSignIn = { state: "waiting", code: "WDJB-MJHT", open: "https://github.com/login/device", check_every: 1 };
    vi.mocked(githubSignInStart).mockResolvedValue(code);
    vi.mocked(githubSignInCheck).mockResolvedValue(ALEX);
    await userEvent.click(await screen.findByRole("button", { name: "Sign in" }));
    await userEvent.click(screen.getByRole("button", { name: "Continue with GitHub" }));
    expect(await screen.findByText("Alex Kim", undefined, { timeout: 4000 })).toBeVisible();
    expect(await screen.findByRole("heading", { name: "Your library in GitHub" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onOpenSettings).toHaveBeenCalledWith("account");
  });

  it("UX-SIGN-11: a code typed after the box was closed signs in all the same", async () => {
    const code: GithubSignIn = { state: "waiting", code: "WDJB-MJHT", open: "https://github.com/login/device", check_every: 1 };
    vi.mocked(githubSignInCheck).mockResolvedValue(ALEX);
    show(code);
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeVisible();
    expect(await screen.findByText("Alex Kim", undefined, { timeout: 4000 })).toBeVisible();
  });

  it("keeps the name when GitHub asks to sign in again, and has Settings when nobody can say", async () => {
    const { unmount } = show({ ...ALEX, state: "sign_in_again" });
    expect(await screen.findByText("Alex Kim")).toBeVisible();
    unmount();
    const { onOpenSettings } = show(new Error("no"));
    await waitFor(() => expect(githubSignIn).toHaveBeenCalledTimes(2));
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(onOpenSettings).toHaveBeenCalledWith("general");
    expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
  });

  it("marks an app update on the way to it", async () => {
    show(ALEX);
    await screen.findByText("Alex Kim");
    act(() => setUpdateNotice({ phase: "available", version: "9.9.9", pct: null }));
    expect(screen.getByTestId("identity-update-dot")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Alex Kim, account and settings, Update available" })).toBeVisible();
  });
});

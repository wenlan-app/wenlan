// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import ContentRenderer from "../ContentRenderer";
import { PageFiles } from "./PageFiles";
import type { Page, PageFile } from "../../../lib/tauri";

const api = vi.hoisted(() => ({
  listPageFiles: vi.fn(),
  settlePageFile: vi.fn(),
  findPageFile: vi.fn(),
  showPageFile: vi.fn(),
  getPage: vi.fn(),
  updatePage: vi.fn(),
}));
vi.mock("../../../lib/tauri", async (original) => ({ ...(await original<object>()), ...api }));

const content = [
  "Footage to reuse.",
  "",
  "> [!material] Gorge paintings",
  "> 6 pictures",
  "> ![](_attachments/gorge.png)",
  "> `/f/gorge/`",
  "",
  "> [!material] Hall",
  "> `/f/hall.png`",
  "",
  "> [!material] Water glints",
  "> 30 s video",
  "> `/f/glints.mp4`",
].join("\n");
const page = { id: "page_m", version: 3, content } as Page;
const file = (card: string, path: string, state: PageFile["state"], more: Partial<PageFile> = {}): PageFile =>
  ({ card, path, state, kind: "image", ...more });

const client = new QueryClient();
const view = (onEdit?: () => void, text = content, more: Partial<Page> = {}, beforeChange?: () => Promise<boolean>) => (
  <QueryClientProvider client={client}>
    <PageFiles page={{ ...page, ...more, content: text }} onEdit={onEdit} beforeChange={beforeChange}>
      <ContentRenderer content={text} variant="detail" preserveMarkdown />
    </PageFiles>
  </QueryClientProvider>
);
const show = (...args: Parameters<typeof view>) => render(view(...args));

beforeEach(() => {
  vi.resetAllMocks();
  client.clear();
  api.showPageFile.mockResolvedValue(null);
  api.settlePageFile.mockResolvedValue({});
  api.listPageFiles.mockResolvedValue([
    file("Gorge paintings", "/f/gorge/", "changed", { kind: "folder", changed_files: ["b.png"] }),
    file("Hall", "/f/hall.png", "missing"),
    file("Water glints", "/f/glints.mp4", "ok", { kind: "video" }),
  ]);
});

describe("material cards", () => {
  it("UX-MATERIAL-1 puts neighbouring cards in one grid and leaves the file paths out", async () => {
    const { container } = show(() => {});
    expect(container.querySelectorAll(".material-grid")).toHaveLength(1);
    expect(container.querySelectorAll(".material-card")).toHaveLength(3);
    expect(container.textContent).not.toContain("/f/");
    expect(container.textContent).not.toContain("[!material]");
    expect(screen.getByText("30 s video")).toBeInTheDocument();
    expect(container.querySelectorAll(".material-card__cover")).toHaveLength(1);
  });

  it("UX-MATERIAL-2 says how many files need a look and marks only their cards", async () => {
    const { container } = show(() => {});
    expect(await screen.findByText("2 files need a look")).toBeInTheDocument();
    const states = [...container.querySelectorAll(".material-card")].map((card) => card.getAttribute("data-state"));
    expect(states).toEqual(["changed", "missing", null]);
    expect(screen.getByRole("button", { name: "Look" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Find it" })).toBeInTheDocument();
  });

  it("UX-MATERIAL-5 names the other pages of a card's files once and opens one there", async () => {
    const film = { page_id: "page_f", title: "The gorge", card: "Paintings" };
    api.listPageFiles.mockResolvedValue([file("Gorge paintings", "/f/gorge/", "ok", { also_in: [film, { ...film, page_id: "page_n", title: "Night boat" }] })]);
    const onOpenCard = vi.fn();
    render(<QueryClientProvider client={client}><PageFiles page={page} onOpenCard={onOpenCard}>
      <ContentRenderer content={content} variant="detail" preserveMarkdown />
    </PageFiles></QueryClientProvider>);
    fireEvent.click(await screen.findByRole("button", { name: "The gorge" }));
    expect(onOpenCard).toHaveBeenCalledWith("page_f", "Paintings");
    expect(document.querySelector(".material-card__also")).toHaveTextContent("Also in The gorge, Night boat");
    expect(document.querySelectorAll(".material-card__also")).toHaveLength(1);
  });

  it("UX-MATERIAL-7 names every file of a card with several and plays the one pressed", async () => {
    const text = ["> [!material] Songs", "> Made with AI", "> - `/f/one.m4a`", "> - `/f/two.m4a`", "> - `/f/gone.m4a`", "> - Short: `/f/short.mp3`", "",
      "> [!material] Boats", "> ![](_attachments/boats.png)", "> `/f/day.mp4` `/f/grade.cube`"].join("\n");
    api.showPageFile.mockImplementation(async (_page: string, path: string) => path);
    api.listPageFiles.mockResolvedValue([
      ...["one.m4a", "two.m4a", "short.mp3"].map((name) => file("Songs", `/f/${name}`, "ok", { kind: "audio" })),
      file("Songs", "/f/gone.m4a", "missing", { kind: "audio" }),
      file("Boats", "/f/day.mp4", "ok", { kind: "video" }),
      file("Boats", "/f/grade.cube", "ok", { kind: "other" }),
    ]);
    const { container } = show(() => {}, text);
    const two = await screen.findByRole("button", { name: "two.m4a" });
    const [songs, boats] = [...container.querySelectorAll(".material-card")];
    expect(songs.textContent).not.toContain("/f/");
    expect([...songs.querySelectorAll(".material-card__file")].map((one) => one.textContent)).toEqual(["one.m4a", "two.m4a", "gone.m4a Can't find the file", "short.mp3"]);
    expect(within(songs as HTMLElement).queryByRole("button", { name: /gone/ })).toBeNull();
    // The first one is ready, and plays only when asked.
    await waitFor(() => expect(songs.querySelector("audio")).toHaveAttribute("aria-label", "one.m4a"));
    expect(songs.querySelector("audio")!.autoplay).toBe(false);
    fireEvent.click(two);
    await waitFor(() => expect(songs.querySelector("audio")).toHaveAttribute("aria-label", "two.m4a"));
    expect(songs.querySelector("audio")!.autoplay).toBe(true);
    expect(songs.querySelectorAll("audio")).toHaveLength(1);
    expect(two).toHaveAttribute("aria-pressed", "true");

    // Pressed again, or the first one that was only ready: it starts anew.
    for (const name of ["two.m4a", "one.m4a"]) {
      const before = songs.querySelector("audio");
      fireEvent.click(within(songs as HTMLElement).getByRole("button", { name }));
      await waitFor(() => expect(songs.querySelector("audio")).toHaveAttribute("aria-label", name));
      expect(songs.querySelector("audio")).not.toBe(before);
      expect(songs.querySelector("audio")!.autoplay).toBe(true);
    }

    // A card with its own picture keeps it until a file is pressed, and gets it back.
    expect(boats.querySelector("video")).toBeNull();
    expect(within(boats as HTMLElement).queryByRole("button", { name: "grade.cube" })).toBeNull();
    const day = within(boats as HTMLElement).getByRole("button", { name: "day.mp4" });
    fireEvent.click(day);
    await waitFor(() => expect(boats.querySelector("video")).toBeInTheDocument());
    fireEvent.click(day);
    expect(boats.querySelector("video")).toBeNull();
  });

  it("forgets the pressed file on another page and names a path in bold or a link", async () => {
    api.showPageFile.mockImplementation(async (_page: string, path: string) => path);
    api.listPageFiles.mockImplementation(async () => ["a", "b", "c"].map((name) => file("Songs", `/f/${name}.m4a`, "ok", { kind: "audio" })));
    const songs = (...lines: string[]) => ["> [!material] Songs", ...lines.map((line) => `> - ${line}`)].join("\n");
    const { container, rerender } = show(() => {}, songs("**Mix:** `/f/a.m4a`", "**`/f/b.m4a`**", "[Take `/f/c.m4a`](https://x.y)"));
    fireEvent.click(await screen.findByRole("button", { name: "b.m4a" }));
    await waitFor(() => expect(container.querySelector("audio")).toHaveAttribute("aria-label", "b.m4a"));
    expect(container.textContent).not.toContain("/f/");
    expect(screen.getByRole("button", { name: "a.m4a" })).toBeInTheDocument();
    expect(screen.getByRole("link")).toHaveTextContent("Take c.m4a");
    expect(container.querySelector("a button")).toBeNull();
    rerender(view(() => {}, songs("`/f/c.m4a`", "`/f/b.m4a`"), { id: "page_other" }));
    await waitFor(() => expect(container.querySelector("audio")).toHaveAttribute("aria-label", "c.m4a"));
    expect(container.querySelector("audio")!.autoplay).toBe(false);
  });

  it("ends a title at its line, also after bold or a path", () => {
    const { container } = show(() => {}, "> [!material] **Hall** at dusk\n> Dropped: too dark\n> ![](_attachments/hall.png)\n> `/f/hall.png`\n\n> [!material] Lake `/f/lake.png`\n> Two *quiet* views");
    expect([...container.querySelectorAll(".material-card__title")].map((title) => title.textContent)).toEqual(["Hall at dusk", "Lake "]);
    const [hall, lake] = [...container.querySelectorAll(".material-card")];
    expect(hall).toHaveAttribute("data-dropped", "here");
    expect(hall.querySelector(".material-card__cover")).not.toBeNull();
    expect(lake).toHaveTextContent("Two quiet views");
    // A card without a title keeps its lines below.
    const untitled = show(() => {}, "> [!material]\n> Dropped: too dark\n> ![](_attachments/hall.png)\n> `/f/hall.png`").container.querySelector(".material-card")!;
    expect(untitled).toHaveAttribute("data-dropped", "here");
    expect(untitled.querySelector(".material-card__title")).toBeEmptyDOMElement();
    expect(untitled.querySelector(".material-card__cover")).not.toBeNull();
  });

  it("UX-MATERIAL-6 fades a dropped card, and says so on another page that uses it", async () => {
    const on = { page_id: "page_l", title: "Library", card: "First try" };
    api.listPageFiles.mockResolvedValue([
      file("First try", "/f/old.png", "ok", { dropped: { reason: "cut off", picked: "Hall" } }),
      file("Hall", "/f/hall.png", "ok", { dropped: { reason: "too dark", picked: "Hall two", on } }),
    ]);
    const onOpenCard = vi.fn();
    const text = "> [!material] First try\n> Dropped for Hall: cut off\n> `/f/old.png`\n\n> [!material] Hall\n> `/f/hall.png`";
    render(<QueryClientProvider client={client}><PageFiles page={{ ...page, content: text }} onOpenCard={onOpenCard}>
      <ContentRenderer content={text} variant="detail" preserveMarkdown />
    </PageFiles></QueryClientProvider>);
    expect(await screen.findByText("Dropped: too dark")).toBeInTheDocument();
    const cards = [...document.querySelectorAll(".material-card")];
    expect(cards.map((card) => card.getAttribute("data-dropped"))).toEqual(["here", "elsewhere"]);
    expect(cards[0].querySelector(".material-card__state")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "See the one picked" }));
    expect(onOpenCard).toHaveBeenCalledWith("page_l", "Hall two");
  });

  it("UX-MATERIAL-2 says on a very big folder's card how many files are not checked", async () => {
    api.listPageFiles.mockResolvedValue([file("Gorge paintings", "/f/gorge/", "ok", { kind: "folder", not_checked: 3214 })]);
    const { container } = show(() => {});
    expect(await screen.findByText("This folder is very big: changes to 3214 of its files are not noticed.")).toBeInTheDocument();
    expect(container.querySelectorAll(".material-card__limit")).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Look" })).toBeNull();
  });

  it("UX-MATERIAL-3 says so when a changed file's card has no earlier picture", async () => {
    for (const path of ["/f/hall.png", "/f/hall.pdf"]) {
      api.listPageFiles.mockResolvedValue([file("Hall", path, "changed")]);
      const { unmount } = show(() => {});
      fireEvent.click(await screen.findByRole("button", { name: "Show it" }));
      expect(screen.getByText("There is no earlier picture to compare with.")).toBeInTheDocument();
      unmount();
      client.clear();
    }
    api.listPageFiles.mockResolvedValue([file("Gorge paintings", "/f/gorge/", "changed", { kind: "folder", changed_files: ["b.png"] })]);
    show(() => {});
    fireEvent.click(await screen.findByRole("button", { name: "Show it" }));
    expect(screen.getByText("Before", { selector: "figcaption" })).toBeInTheDocument();
    expect(screen.queryByText("There is no earlier picture to compare with.")).toBeNull();
  });

  it("UX-MATERIAL-3 settles the files one after another", async () => {
    api.findPageFile.mockResolvedValue(["/f/moved/hall.png"]);
    api.getPage.mockResolvedValue({ ...page, version: 4 });
    api.updatePage.mockResolvedValue({ outcome: "saved" });
    show(() => {});
    fireEvent.click(await screen.findByRole("button", { name: "Show them" }));
    const dialog = screen.getByRole("dialog", { name: "Gorge paintings" });
    expect(within(dialog).getByText("1 of 2")).toBeInTheDocument();
    expect(within(dialog).getByText("b.png")).toBeInTheDocument();
    const fine = within(dialog).getByRole("button", { name: "Still fine" });
    fine.focus();
    fireEvent.click(fine);
    expect(dialog).toHaveFocus();
    await waitFor(() => expect(api.settlePageFile).toHaveBeenCalledWith("page_m", "/f/gorge/", "fine"));

    expect(await screen.findByRole("dialog", { name: "Hall" })).toBeInTheDocument();
    expect(await screen.findByText("/f/moved/hall.png")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Use this file" }));
    await waitFor(() => expect(api.updatePage).toHaveBeenCalledWith(expect.objectContaining({
      content: content.replace("/f/hall.png", "/f/moved/hall.png"),
      expectedVersion: 4,
    })));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("asks where a missing file is when it is not nearby, and says when saving failed", async () => {
    api.findPageFile.mockImplementation(async (_page, _path, at) => (at === "/g/hall.png" ? [at] : []));
    api.getPage.mockResolvedValue(page);
    api.updatePage.mockResolvedValue({ outcome: "conflict" });
    show(() => {});
    fireEvent.click(await screen.findByRole("button", { name: "Find it" }));
    const input = await screen.findByLabelText("Full path of the file");
    const use = screen.getByRole("button", { name: "Use this file" });
    expect(use).toBeDisabled();
    fireEvent.change(input, { target: { value: "/g/hal.png" } });
    fireEvent.click(use);
    expect(await screen.findByRole("alert")).toHaveTextContent("There's no file at that path.");
    expect(api.updatePage).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: '"/g/hall.png"' } });
    await waitFor(() => expect(use).toBeEnabled());
    fireEvent.click(use);
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("That didn't work"));
    expect(api.updatePage).toHaveBeenCalledOnce();
    expect(screen.getByRole("dialog", { name: "Hall" })).toBeInTheDocument();
  });

  it("changes nothing while the person's own typing could not be saved", async () => {
    api.findPageFile.mockResolvedValue(["/f/moved/hall.png"]);
    show(() => {}, content, {}, async () => false);
    fireEvent.click(await screen.findByRole("button", { name: "Find it" }));
    await screen.findByText("/f/moved/hall.png");
    fireEvent.click(screen.getByRole("button", { name: "Use this file" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("That didn't work");
    expect(api.updatePage).not.toHaveBeenCalled();
  });

  it("keeps the notice while typing, not for a page without cards or another page", async () => {
    const { rerender } = show(() => {});
    await screen.findByText("2 files need a look");
    api.listPageFiles.mockReturnValue(new Promise(() => {}));
    rerender(view(() => {}, `${content}\n\nMore`, { version: 4 }));
    expect(screen.getByText("2 files need a look")).toBeInTheDocument();
    rerender(view(() => {}, "The cards are gone.", { version: 5 }));
    expect(screen.queryByText("2 files need a look")).toBeNull();
    rerender(view(() => {}, content, { id: "page_other", version: 1 }));
    expect(screen.queryByText("2 files need a look")).toBeNull();
  });

  it("shows the states without buttons to a reader who cannot change the page", async () => {
    show(undefined);
    expect(await screen.findByText("File changed")).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("UX-MATERIAL-9 says what is up with a file the text names, right after it, and settles it", async () => {
    const list = "- Water glints `/f/water glints.mp4`\n- Boat `/f/boat.mov`\n- Rain `/f/rain.wav`\n- Code `/f/main.rs`\n\n```\n/f/rain.wav\n```";
    api.listPageFiles.mockResolvedValue([
      file("water glints.mp4", "/f/water glints.mp4", "changed", { kind: "video" }),
      file("boat.mov", "/f/boat.mov", "ok", { kind: "video" }),
      file("rain.wav", "/f/rain.wav", "stopped", { kind: "audio" }),
    ]);
    show(() => {}, list);
    const [glints, boat, rain, code] = await screen.findAllByRole("listitem");
    expect(await within(glints).findByText(/File changed/)).toBeInTheDocument();
    expect(boat.textContent).toBe("Boat /f/boat.mov");
    expect(document.querySelector("pre")!.querySelector(".text-file-state")).toBeNull();
    expect(code.textContent).toBe("Code /f/main.rs");
    fireEvent.click(within(rain).getByRole("button", { name: "Track again: rain.wav" }));
    await waitFor(() => expect(api.settlePageFile).toHaveBeenCalledWith("page_m", "/f/rain.wav", "fine"));
    fireEvent.click(within(glints).getByRole("button", { name: "Look: water glints.mp4" }));
    const dialog = screen.getByRole("dialog", { name: "water glints.mp4" });
    expect(within(dialog).getByRole("button", { name: "Edit the text" })).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Still fine" }));
    await waitFor(() => expect(api.settlePageFile).toHaveBeenCalledWith("page_m", "/f/water glints.mp4", "fine"));
  });

  it("UX-MATERIAL-6 says right after a file's name in the text which other page dropped it, unless this page speaks for itself", async () => {
    const on = { page_id: "page_l", title: "Library", card: "Rain" };
    const dropped = { reason: "too busy", picked: "Storm", on };
    api.listPageFiles.mockResolvedValue([
      file("rain.wav", "/f/rain.wav", "ok", { kind: "audio", dropped }),
      file("boat.wav", "/f/boat.wav", "missing", { kind: "audio", dropped: { reason: "", on } }),
      file("wind.wav", "/f/wind.wav", "ok", { kind: "audio", dropped, said: "Picked: calmer" }),
      file("sea.wav", "/f/sea.wav", "ok", { kind: "audio", dropped: { reason: "cut off" }, said: "Dropped: cut off" }),
    ]);
    const onOpenCard = vi.fn();
    const text = "- Opens on `/f/rain.wav`\n- Boat `/f/boat.wav`\n- `/f/wind.wav` Picked: calmer\n- `/f/sea.wav` Dropped: cut off";
    render(<QueryClientProvider client={client}><PageFiles page={{ ...page, content: text }} onOpenCard={onOpenCard}>
      <ContentRenderer content={text} variant="detail" preserveMarkdown />
    </PageFiles></QueryClientProvider>);
    const [rain, boat, wind, sea] = await screen.findAllByRole("listitem");
    expect(await within(rain).findByText(/Dropped in Library: too busy/)).toBeInTheDocument();
    expect(boat.querySelector('[data-state="missing"]')).not.toBeNull();
    expect(boat.querySelector('[data-state="dropped"]')!.textContent).toBe("Dropped in Library");
    expect(wind.textContent).toBe("/f/wind.wav Picked: calmer");
    expect(sea.textContent).toBe("/f/sea.wav Dropped: cut off");
    fireEvent.click(within(rain).getByRole("button", { name: "See the one picked" }));
    expect(onOpenCard).toHaveBeenCalledWith("page_l", "Storm");
  });

  it("opens the picked card only, when the file's name stands in a link", async () => {
    const on = { page_id: "page_l", title: "Library", card: "Rain" };
    api.listPageFiles.mockResolvedValue([file("rain.wav", "/f/rain.wav", "ok", { kind: "audio", dropped: { reason: "", picked: "Storm", on } })]);
    const onOpenCard = vi.fn();
    const linked = vi.fn();
    const text = "- [`/f/rain.wav`](https://example.com)";
    render(<QueryClientProvider client={client}><PageFiles page={{ ...page, content: text }} onOpenCard={onOpenCard}>
      <div onClick={linked}><ContentRenderer content={text} variant="detail" preserveMarkdown /></div>
    </PageFiles></QueryClientProvider>);
    const press = await screen.findByRole("button", { name: "See the one picked" });
    expect(fireEvent.click(press)).toBe(false);
    expect(onOpenCard).toHaveBeenCalledTimes(1);
    expect(linked).not.toHaveBeenCalled();
  });

  it("follows a stopped file again and asks nothing for a page without cards", async () => {
    api.listPageFiles.mockResolvedValue([file("Hall", "/f/hall.png", "stopped")]);
    const { unmount } = show(() => {});
    fireEvent.click(await screen.findByRole("button", { name: "Track again" }));
    await waitFor(() => expect(api.settlePageFile).toHaveBeenCalledWith("page_m", "/f/hall.png", "fine"));
    unmount();
    api.listPageFiles.mockClear();
    show(() => {}, "> [!note] Just a note");
    expect(api.listPageFiles).not.toHaveBeenCalled();
  });
});

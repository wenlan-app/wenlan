// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { FolderColumnResizeHandle, useFolderColumnWidth } from "./FolderColumnResizeHandle";

function Column() {
  const { width, preview, commit } = useFolderColumnWidth();
  return <FolderColumnResizeHandle width={width} onPreview={preview} onCommit={commit} />;
}
const handle = () => screen.getByRole("separator");
beforeEach(() => localStorage.clear());

it("follows the drag, stops at its limits and is remembered", () => {
  render(<Column />);
  expect(handle()).toHaveAttribute("aria-valuenow", "240");
  fireEvent.pointerDown(handle(), { button: 0, pointerId: 1, clientX: 100 });
  fireEvent.pointerMove(handle(), { pointerId: 1, clientX: 150 });
  expect(handle()).toHaveAttribute("aria-valuenow", "290");
  fireEvent.pointerMove(handle(), { pointerId: 1, clientX: 900 });
  fireEvent.pointerUp(handle(), { pointerId: 1, clientX: 900 });
  expect(handle()).toHaveAttribute("aria-valuenow", "360");
  cleanup();
  render(<Column />);
  expect(handle()).toHaveAttribute("aria-valuenow", "360");
});

it("goes back on Escape and moves with the arrow keys", () => {
  render(<Column />);
  fireEvent.pointerDown(handle(), { button: 0, pointerId: 1, clientX: 100 });
  fireEvent.pointerMove(handle(), { pointerId: 1, clientX: 150 });
  fireEvent.keyDown(handle(), { key: "Escape" });
  expect(handle()).toHaveAttribute("aria-valuenow", "240");
  fireEvent.keyDown(handle(), { key: "ArrowRight" });
  expect(handle()).toHaveAttribute("aria-valuenow", "260");
});

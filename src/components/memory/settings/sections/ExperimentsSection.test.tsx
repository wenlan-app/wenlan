import { act, render, screen, fireEvent } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { forgetLoadedExperiments, setExperiment, useExperiment } from "../../../../lib/experiments";
import { SETTINGS_GROUPS } from "../SettingsSidebar";
import ExperimentsSection from "./ExperimentsSection";

function Probe() {
  const [on] = useExperiment("things");
  return <span data-testid="probe">{on ? "on" : "off"}</span>;
}
function SidebarProbe() {
  const [on] = useExperiment("new-sidebar");
  return <span data-testid="sidebar-probe">{on ? "on" : "off"}</span>;
}

describe("Experiments settings", () => {
  afterEach(() => act(() => { setExperiment("things", false); setExperiment("new-sidebar", true); }));

  it("UX-HOME-1 is its own last Settings tab, says what an experiment is, and turns what you're working on on and off", () => {
    expect(SETTINGS_GROUPS[SETTINGS_GROUPS.length - 1]?.id).toBe("experiments");
    render(<><ExperimentsSection /><Probe /></>);
    expect(screen.getByText(/Turning one off never deletes anything/)).toBeInTheDocument();
    expect(screen.getByTestId("probe")).toHaveTextContent("off");
    fireEvent.click(screen.getByRole("button", { name: "What you're working on" }));
    expect(screen.getByTestId("probe")).toHaveTextContent("on");
  });

  it("has the new sidebar on by default, saves turning it off, and shows the change after a reload", () => {
    const view = render(<><ExperimentsSection /><SidebarProbe /></>);
    const toggle = () => screen.getByRole("button", { name: "New sidebar" });
    expect(screen.getByText(/A change applies after a reload/)).toBeInTheDocument();
    expect(toggle()).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("on");
    expect(screen.queryByText("Reload Wenlan to see it.")).not.toBeInTheDocument();
    fireEvent.click(toggle());
    expect(toggle()).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("on");
    expect(screen.getByText("Reload Wenlan to see it.")).toBeInTheDocument();
    fireEvent.click(toggle());
    expect(screen.queryByText("Reload Wenlan to see it.")).not.toBeInTheDocument();
    // Another tab turns it off: this one still shows what it loaded with.
    act(() => {
      localStorage.setItem("wenlan-experiment-new-sidebar", "off");
      window.dispatchEvent(new StorageEvent("storage", { key: "wenlan-experiment-new-sidebar", newValue: "off" }));
    });
    expect(toggle()).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("on");
    // A reload reads the stored choice.
    view.unmount();
    forgetLoadedExperiments();
    render(<SidebarProbe />);
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("off");
  });
});

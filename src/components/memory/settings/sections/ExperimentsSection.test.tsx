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
  afterEach(() => act(() => { setExperiment("things", false); setExperiment("new-sidebar", false); }));

  it("UX-HOME-1 is its own last Settings tab, says what an experiment is, and turns what you're working on on and off", () => {
    expect(SETTINGS_GROUPS[SETTINGS_GROUPS.length - 1]?.id).toBe("experiments");
    render(<><ExperimentsSection /><Probe /></>);
    expect(screen.getByText(/Turning one off never deletes anything/)).toBeInTheDocument();
    expect(screen.getByTestId("probe")).toHaveTextContent("off");
    fireEvent.click(screen.getByRole("button", { name: "What you're working on" }));
    expect(screen.getByTestId("probe")).toHaveTextContent("on");
  });

  it("keeps the new sidebar off by default, saves the switch, and shows the change after a reload", () => {
    const view = render(<><ExperimentsSection /><SidebarProbe /></>);
    const toggle = () => screen.getByRole("button", { name: "Try the new sidebar" });
    expect(screen.getByText(/A change applies after a reload/)).toBeInTheDocument();
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("off");
    expect(screen.queryByText("Reload Wenlan to see it.")).not.toBeInTheDocument();
    fireEvent.click(toggle());
    expect(toggle()).toHaveAttribute("aria-pressed", "true");
    expect(localStorage.getItem("wenlan-experiment-new-sidebar")).toBe("on");
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("off");
    expect(screen.getByText("Reload Wenlan to see it.")).toBeInTheDocument();
    fireEvent.click(toggle());
    expect(screen.queryByText("Reload Wenlan to see it.")).not.toBeInTheDocument();
    // Another tab turns it on: this one still shows what it loaded with.
    act(() => {
      localStorage.setItem("wenlan-experiment-new-sidebar", "on");
      window.dispatchEvent(new StorageEvent("storage", { key: "wenlan-experiment-new-sidebar", newValue: "on" }));
    });
    expect(toggle()).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("off");
    // A reload reads the stored choice.
    view.unmount();
    forgetLoadedExperiments();
    render(<SidebarProbe />);
    expect(screen.getByTestId("sidebar-probe")).toHaveTextContent("on");
  });
});

// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import ActivityStatus from "./ActivityStatus";
import { OrganizeActionsContext } from "../askAi/TurnIntoPages";
import type { ActivityResponse } from "../../../lib/tauri";
const getActivityMock = vi.hoisted(() => vi.fn());
vi.mock("../../../lib/tauri", () => ({ getActivity: getActivityMock }));
const response: ActivityResponse = {
 state: "blocked", last_activity_at: null,
 everyday: {job:"everyday",lane:"none",model:null,mode:"unconfigured",available:false},
 synthesis: {job:"synthesis",lane:"on_device",model:"test",mode:"pinned",available:true},
 refinement:{ready_for_review:0,not_ready: 0, found_not_applied: 0,groups:[]},
 assets:[
 {kind:"pages",state:"idle",done:2,total:2,blocked:0,steps:[]},
 {kind:"memories",state:"blocked",done:4,total:8,blocked:4,steps:[{name:"store",state:"idle",done:8,total:8,failed:0,job:null}]},
 {kind:"entities",state:"blocked",done:0,total:8,blocked:8,steps:[{name:"detect",state:"blocked",done:0,total:8,failed:0,job:"everyday"},{name:"confirm",state:"idle",done:1,total:3,failed:0,job:null}]},
 ],
};
const unconfigured: ActivityResponse = {...response,synthesis:{...response.everyday,job:"synthesis"}};
function setup(data: ActivityResponse | Error = response, onOpenIntelligence?: () => void) {
 if (data instanceof Error) getActivityMock.mockRejectedValue(data);
 else getActivityMock.mockResolvedValue(data);
 const client = new QueryClient({defaultOptions:{queries:{retry:false}}});
 const onOpenActivity=vi.fn();
 const actions=onOpenIntelligence ? {onOpenIntelligence,onOpenActivity,onConnectTool:vi.fn(),onSelectPage:vi.fn()} : null;
 render(<QueryClientProvider client={client}>
  <OrganizeActionsContext.Provider value={actions}><ActivityStatus onOpenActivity={onOpenActivity}/></OrganizeActionsContext.Provider>
  <button>Outside</button>
 </QueryClientProvider>);
 return {client,onOpenActivity};
}
beforeEach(()=>getActivityMock.mockReset());
describe("restored activity summary",()=>{
 it("leads with the unavailable model, shows only the waiting count and opens model settings",async()=>{
  const onOpenIntelligence=vi.fn();
  const {onOpenActivity}=setup({
   ...response,
   synthesis:{...response.synthesis,mode:"pinned_unavailable",available:false},
   assets:[{kind:"pages",state:"blocked",done:315,total:362,blocked:47,steps:[]}],
  },onOpenIntelligence);
  const trigger=screen.getByTestId("activity-status");
  await userEvent.click(trigger);
  expect(await screen.findByText("Page updates paused. Your AI model is unavailable.")).toBeVisible();
  expect(screen.getByText("47 pages waiting to be updated")).toHaveClass("mem-activity-summary-description");
  expect(screen.queryByTestId("activity-asset-count-pages")).toBeNull();
  expect(screen.queryByTestId("activity-asset-bar-pages")).toBeNull();
  const settings=screen.getByRole("button",{name:"Check model settings"});
  await userEvent.tab();expect(settings).toHaveFocus();
  await userEvent.click(settings);
  expect(onOpenIntelligence).toHaveBeenCalledOnce();
  expect(onOpenActivity).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(trigger).toHaveFocus();
 });
 it("names a missing choice without offering settings outside the main window",async()=>{
  setup({...unconfigured,state:"up_to_date"});
  await userEvent.click(screen.getByTestId("activity-status"));
  expect(await screen.findByText("Page updates paused. No AI model is chosen.")).toBeVisible();
  expect(screen.queryByRole("button",{name:"Check model settings"})).toBeNull();
  await userEvent.tab();expect(screen.getByTestId("activity-summary-open")).toHaveFocus();
 });
 it("says no model is chosen when only the page job is unset and the everyday job is down",async()=>{
  setup({...response,everyday:{...response.everyday,mode:"pinned_unavailable"},synthesis:{...unconfigured.synthesis},state:"up_to_date"});
  await userEvent.click(screen.getByTestId("activity-status"));
  expect(await screen.findByText("Page updates paused. No AI model is chosen.")).toBeVisible();
 });
 it("shows the paused lead when the page model is down and the everyday model works",async()=>{
  setup({...response,everyday:{...response.everyday,mode:"pinned",available:true},synthesis:{...response.synthesis,mode:"pinned_unavailable",available:false}});
  await userEvent.click(screen.getByTestId("activity-status"));
  expect(await screen.findByText("Page updates paused. Your AI model is unavailable.")).toBeVisible();
 });
 it("has no no-model line on demand",async()=>{
  setup({...unconfigured,state:"off"});await userEvent.click(screen.getByTestId("activity-status"));
  await screen.findByTestId("activity-summary-on-demand");
  expect(screen.queryByTestId("activity-summary-no-model")).toBeNull();
 });
 it("shows Pages only, and no settings action",async()=>{
  setup();await userEvent.click(screen.getByTestId("activity-status"));
  await screen.findByTestId("activity-asset-count-pages");
  expect(screen.getByTestId("activity-asset-count-pages")).toHaveTextContent("2");
  expect(screen.queryByTestId("activity-asset-memories")).toBeNull();
  expect(screen.queryByTestId("activity-asset-entities")).toBeNull();
  expect(screen.getByTestId("activity-summary-last")).toHaveTextContent("Nothing has run yet");
  expect(screen.queryByRole("button",{name:/model|settings/i})).toBeNull();
  expect(screen.getByTestId("activity-status-icon")).toHaveAttribute("data-icon-kind","pulse");
 });
 it("omits processing bars when background work is off",async()=>{
  setup({...response,state:"off"});await userEvent.click(screen.getByTestId("activity-status"));
  await screen.findByTestId("activity-asset-count-pages");
  expect(screen.queryByTestId("activity-asset-bar-pages")).toBeNull();
  expect(screen.queryByTestId("activity-asset-memories")).toBeNull();
  expect(screen.getByTestId("activity-summary-on-demand")).toHaveTextContent("On demand");
 });
 it("closes on Escape with focus returned, and reopens from the keyboard",async()=>{
  setup();const trigger=screen.getByTestId("activity-status");await userEvent.click(trigger);
  await screen.findByTestId("activity-asset-count-pages");
  await userEvent.tab();expect(screen.getByTestId("activity-summary-open")).toHaveFocus();
  await userEvent.keyboard("{Escape}");expect(screen.queryByRole("dialog")).toBeNull();expect(trigger).toHaveFocus();
  await userEvent.keyboard("{Enter}");expect(screen.getByRole("dialog")).toBeVisible();
 });
 it("closes when focus or a pointer leaves without taking focus back",async()=>{
  setup();await userEvent.click(screen.getByTestId("activity-status"));await userEvent.click(screen.getByText("Outside"));
  expect(screen.queryByRole("dialog")).toBeNull();expect(screen.getByText("Outside")).toHaveFocus();
 });
 it("shows errors instead of guessed counts, and can read again",async()=>{
  setup(new Error("offline"));
  await userEvent.click(screen.getByTestId("activity-status"));
  await screen.findByRole("alert");expect(screen.queryByTestId("activity-asset-count-pages")).toBeNull();
  getActivityMock.mockResolvedValue(response);await userEvent.click(screen.getByRole("button",{name:"Read again"}));
  await waitFor(()=>expect(screen.getByTestId("activity-asset-count-pages")).toHaveTextContent("2"));
 });
});

// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { isNoteView, isTabView, matchesNote, noteId, noteReadingKey, keepNoteTab, openPreviewNoteTab, promoteNoteTab, reorderNoteTab, upsertNoteTab } from "./noteTabState";
describe("note tab identities", () => {
 it("deduplicates repeated canonical opens and preserves label", () => {
  const first=upsertNoteTab([], {kind:"page",pageId:"a"}).map(tab=>({...tab,title:"A"}));
  const second=upsertNoteTab(first,{kind:"page",pageId:"b"});
  expect(upsertNoteTab(second,{kind:"page",pageId:"a",mode:"read"})).toHaveLength(2);
  expect(upsertNoteTab(second,{kind:"page",pageId:"a"})[0].title).toBe("A");
 });
 it("keeps separate unsaved sessions and promotes saved draft identity in place", () => {
  const a={kind:"page-draft",space:null,sessionKey:1} as const;
  const b={...a,sessionKey:2};
  const tabs=upsertNoteTab(upsertNoteTab([],a),b);
  const saved=upsertNoteTab(tabs,{...a,draftId:"saved"});
  expect(saved).toHaveLength(2);expect(saved[0].key).toBe(tabs[0].key);
  expect(matchesNote(saved[0],{...a,draftId:"saved",sessionKey:9})).toBe(true);
 });
 it("publishes a not-yet-identified draft without a ghost or duplicate tab", () => {
  const draft={kind:"page-draft",space:null,sessionKey:4} as const;
  const tabs=upsertNoteTab(upsertNoteTab([],draft),{kind:"page",pageId:"published"});
  const next=promoteNoteTab(tabs,draft,{kind:"page",pageId:"published"});
  expect(next).toHaveLength(1);expect(next[0].key).toBe(tabs[0].key);
  expect(next[0].view).toEqual({kind:"page",pageId:"published"});
 });
});

describe("stable tab drop ordering", () => {
 const notes = ["a", "b", "c"].map(id => ({ key: id, title: id, view: { kind: "page" as const, pageId: id } }));
 it("moves before the destination without replacing any editor identity", () => {
  const next = reorderNoteTab(notes, "c", "b");
  expect(next.map(tab=>tab.key)).toEqual(["a","c","b"]);
  expect(next[1]).toBe(notes[2]);
  expect(notes.map(tab=>tab.key)).toEqual(["a","b","c"]);
 });
 it("appends and treats self or disappeared target as a no-op", () => {
  expect(reorderNoteTab(notes,"a",null).map(tab=>tab.key)).toEqual(["b","c","a"]);
  expect(reorderNoteTab(notes,"a","a")).toEqual(notes);
  expect(reorderNoteTab(notes,"a","removed")).toEqual(notes);
  expect(reorderNoteTab(notes,"removed","b")).toEqual(notes);
 });
 it("keeps a draft's reading key stable across its first save", () => {
  expect(noteReadingKey({kind:"page-draft",space:null,sessionKey:4})).toBe(noteReadingKey({kind:"page-draft",space:null,sessionKey:4,draftId:"saved"}));
  expect(noteReadingKey({kind:"page",pageId:"saved"})).toBe("page:saved");
 });
 it("UX-SKILL-42: a skill is a tab by its name, a rules tile by its key; neither is a page and neither matches one", () => {
  const skill={kind:"skill-tile",name:"ship"} as const;
  const rule={kind:"rule-tile",key:"tool-codex",title:"Codex"} as const;
  const tabs=upsertNoteTab(upsertNoteTab(upsertNoteTab([],{kind:"page",pageId:"ship"}),skill),rule);
  expect(tabs.map(tab=>[tab.key,tab.title])).toEqual([["note:ship",""],["skill:ship","ship"],["rule:tool-codex","Codex"]]);
  // Opening again finds the same tab; the page with the same word is another tab.
  expect(upsertNoteTab(tabs,skill)).toHaveLength(3);
  expect(upsertNoteTab(tabs,{...rule,title:"Codex (renamed)"})).toHaveLength(3);
  expect(upsertNoteTab(tabs,{kind:"skill-tile",name:"other"})).toHaveLength(4);
  expect(matchesNote(tabs[0],skill)).toBe(false);
  expect(matchesNote(tabs[1],{kind:"page",pageId:"ship"})).toBe(false);
  expect(matchesNote(tabs[1],{kind:"page-draft",space:null})).toBe(false);
  expect(noteId(skill)).toBeUndefined();
  expect([isNoteView(skill),isTabView(skill),isTabView(rule),isNoteView({kind:"page",pageId:"a"})]).toEqual([false,true,true,true]);
  expect(isTabView({kind:"pages"})).toBe(false);
  // They reorder like any tab.
  expect(reorderNoteTab(tabs,"rule:tool-codex","note:ship").map(tab=>tab.key)).toEqual(["rule:tool-codex","note:ship","skill:ship"]);
 });
});

describe("preview tabs", () => {
 it("a click replaces the preview tab in place and leaves kept tabs alone", () => {
  const a=openPreviewNoteTab([],{kind:"page",pageId:"a"},"A");
  const b=openPreviewNoteTab(a,{kind:"page",pageId:"b"},"B");
  expect(b.map(tab=>tab.key)).toEqual(["note:b"]);expect(b[0].title).toBe("B");expect(b[0].preview).toBe(true);
  const kept=keepNoteTab(b,"note:b");expect(kept[0].preview).toBe(false);
  const c=openPreviewNoteTab(kept,{kind:"page",pageId:"c"});
  expect(c.map(tab=>tab.key)).toEqual(["note:b","note:c"]);
  expect(openPreviewNoteTab(c,{kind:"page",pageId:"d"}).map(tab=>tab.key)).toEqual(["note:b","note:d"]);
  expect(openPreviewNoteTab(c,{kind:"page",pageId:"b"})).toHaveLength(2);
 });
});

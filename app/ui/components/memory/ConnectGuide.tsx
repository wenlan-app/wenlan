// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ArrowSquareOut, CaretRight, Check, Copy } from "@phosphor-icons/react";
import { clipboardWrite } from "../../lib/tauri";
import { Button } from "./settings/primitives";
import "./pairingApproval.css";
import "./remoteOtherAppsGuide.css";

type Guide = "claude" | "claude-link" | "chatgpt" | "other" | "work";

/** Buttons to press in the other app, drawn like buttons, in the order they are pressed. */
function Press({ path }: { path: string[] }) {
  return <span className="guide-press">{path.map((name, index) => (
    <span key={name}>{index > 0 && <CaretRight size={11} aria-hidden="true" />}<kbd>{name}</kbd></span>
  ))}</span>;
}

function Step({ title, children }: { title: string; children?: ReactNode }) {
  return <li><strong>{title}</strong>{children}</li>;
}

export function ConnectGuide({ guide, relayUrl, onOpen, onGuide, returnFocus, onClose }: {
  guide: Guide; relayUrl: string; onOpen: (app: "claude" | "chatgpt") => void; onGuide: (guide: Guide) => void;
  returnFocus: HTMLElement | null; onClose: () => void;
}) {
  const { t } = useTranslation();
  const panel = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const [copied, setCopied] = useState(false);
  useEffect(() => { panel.current?.focus(); return () => { if (returnFocus?.isConnected) returnFocus.focus(); }; }, [returnFocus]);
  const copy = async (text: string) => { try { await clipboardWrite(text); setCopied(true); } catch { setCopied(false); } };
  const copyButton = (text: string, label: string) => (
    <Button variant="secondary" size="sm" onClick={() => { void copy(text); }}>
      {copied ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}{copied ? "Copied" : label}
    </Button>
  );
  const message = `Could you add Wenlan to our Claude?\n1. Open Organization settings, then Connectors\n2. Press Add, Custom, Web\n3. Paste ${relayUrl}`;
  const title = { claude: "Add Wenlan to Claude", "claude-link": "Add Wenlan to Claude", chatgpt: "Add Wenlan to ChatGPT", other: "Add Wenlan to another app", work: "Claude at work" }[guide];
  return (
    <div className="pairing-approval-backdrop">
      <div ref={panel} tabIndex={-1} role="dialog" aria-modal="true" aria-labelledby={titleId} className="pairing-approval-panel remote-guide-panel"
        onKeyDown={(event) => { if (event.key === "Escape") onClose(); }}>
        <h2 id={titleId}>{title}</h2>
        <ol className="guide-steps">
          {guide === "claude" && <>
            <Step title="Open Wenlan in Claude"><p>It's in Claude's plugin directory.</p>
              <Button variant="secondary" size="sm" onClick={() => onOpen("claude")}>Open Claude<ArrowSquareOut size={14} aria-hidden="true" /></Button></Step>
            <Step title="Press"><Press path={["Add", "Connect"]} /></Step>
          </>}
          {guide === "claude-link" && <>
            <Step title="Open Claude"><p>Add Wenlan by its link. The name and link are already filled in.</p>
              <Button variant="secondary" size="sm" onClick={() => onOpen("claude")}>Open Claude<ArrowSquareOut size={14} aria-hidden="true" /></Button></Step>
            <Step title="Press"><Press path={["Continue", "Add", "Connect"]} /></Step>
          </>}
          {guide === "chatgpt" && <>
            <Step title="Open ChatGPT"><p>Your link is copied for you.</p>
              <Button variant="secondary" size="sm" onClick={() => onOpen("chatgpt")}>Open ChatGPT<ArrowSquareOut size={14} aria-hidden="true" /></Button></Step>
            <Step title="Press"><Press path={["+", "Add custom MCP server"]} /></Step>
            <Step title="Fill in"><dl><dt>Name</dt><dd>Wenlan</dd><dt>Server URL</dt><dd>Paste your link</dd></dl></Step>
            <Step title="Finish"><Press path={["I understand", "Create as a plugin"]} /></Step>
          </>}
          {guide === "other" && <>
            <Step title="In the app's settings"><Press path={["Connectors", "Add custom connector"]} /></Step>
            <Step title="Paste your link"><span className="remote-guide-link"><code>{relayUrl}</code>{copyButton(relayUrl, "Copy")}</span></Step>
          </>}
          {guide === "work" && <>
            <Step title="Ask whoever runs Claude at your company">
              <div className="guide-message">
                <p>Could you add Wenlan to our Claude?</p>
                <ol><li>Open Organization settings, then Connectors</li><li>Press Add, Custom, Web</li><li>Paste {relayUrl}</li></ol>
              </div>
              {copyButton(message, "Copy message")}</Step>
            <Step title="When they've added it, in Claude"><Press path={["Connectors", "Connect"]} /></Step>
          </>}
          <Step title="Press Allow in Wenlan"><p>The question opens by itself.</p></Step>
        </ol>
        <div className="guide-foot">
          {guide.startsWith("claude") && <span className="guide-links">
            <button type="button" className="claude-at-work" onClick={() => onGuide("work")}>Using Claude at work?</button>
            {guide === "claude" && <button type="button" className="claude-at-work" onClick={() => onGuide("claude-link")}>Can't find it?</button>}
          </span>}
          {guide === "chatgpt" && <p>Can't find it? Some ChatGPT plans don't have it.</p>}
          {guide === "work" && <p>Everyone connects their own library.</p>}
          {guide === "other" && <p>For example Muse.</p>}
          <Button variant={guide.startsWith("claude") || guide === "chatgpt" ? "secondary" : "primary"} onClick={onClose}>{t("remoteAccess.done")}</Button>
        </div>
      </div>
    </div>
  );
}

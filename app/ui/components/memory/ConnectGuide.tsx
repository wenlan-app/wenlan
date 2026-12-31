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
  guide: Guide; relayUrl: string; onOpen: (app: "claude" | "claude-link" | "chatgpt") => void; onGuide: (guide: Guide) => void;
  returnFocus: HTMLElement | null; onClose: () => void;
}) {
  const { t } = useTranslation();
  const panel = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const [copied, setCopied] = useState(false);
  const [chatCopyStatus, setChatCopyStatus] = useState<"pending" | "copied" | "failed">("pending");
  useEffect(() => { panel.current?.focus(); return () => { if (returnFocus?.isConnected) returnFocus.focus(); }; }, [returnFocus]);
  const copy = async (text: string) => { try { await clipboardWrite(text); setCopied(true); } catch { setCopied(false); } };
  useEffect(() => { if (guide === "other") { void clipboardWrite(relayUrl).then(() => setCopied(true)).catch(() => setCopied(false)); } else setCopied(false); }, [guide, relayUrl]);
  useEffect(() => {
    if (guide !== "chatgpt") return;
    let current = true;
    setChatCopyStatus("pending");
    void clipboardWrite(relayUrl).then(() => { if (current) setChatCopyStatus("copied"); }).catch(() => { if (current) setChatCopyStatus("failed"); });
    return () => { current = false; };
  }, [guide, relayUrl]);
  const copyButton = (text: string, label: string) => (
    <Button variant="secondary" size="sm" onClick={() => { void copy(text); }}>
      {copied ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}{copied ? t("remoteAccess.copied") : label}
    </Button>
  );
  const message = t("remoteAccess.ownerMessage", { url: relayUrl });
  const titles = { claude: "remoteAccess.claudeTitle", "claude-link": "remoteAccess.claudeTitle", chatgpt: "remoteAccess.chatTitle", other: "remoteAccess.otherTitle", work: "remoteAccess.workTitle" } as const;
  const title = t(titles[guide]);
  return (
    <div className="pairing-approval-backdrop">
      <div ref={panel} tabIndex={-1} role="dialog" aria-modal="true" aria-labelledby={titleId} className="pairing-approval-panel remote-guide-panel"
        onKeyDown={(event) => {
          if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onClose(); return; }
          if (event.key !== "Tab") return;
          const controls = Array.from(panel.current?.querySelectorAll<HTMLElement>("button:not(:disabled), a[href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex='-1'])") ?? []);
          const first = controls[0]; const last = controls[controls.length - 1];
          if (!first || !last) { event.preventDefault(); panel.current?.focus(); }
          else if (event.shiftKey && (document.activeElement === first || document.activeElement === panel.current)) { event.preventDefault(); last.focus(); }
          else if (!event.shiftKey && (document.activeElement === last || document.activeElement === panel.current)) { event.preventDefault(); first.focus(); }
        }}>
        <h2 id={titleId}>{title}</h2>
        <ol className="guide-steps">
          {guide === "claude" && <>
            <Step title={t("remoteAccess.openClaudeTitle")}><p>{t("remoteAccess.directoryHint")}</p><Button variant="secondary" size="sm" onClick={() => onOpen("claude")}>{t("remoteAccess.openClaude")}<ArrowSquareOut size={14} aria-hidden="true" /></Button></Step>
            <Step title={t("remoteAccess.press")}><Press path={[t("remoteAccess.pathAdd"), t("remoteAccess.pathConnect")]} /></Step>
          </>}
          {guide === "claude-link" && <>
            <Step title={t("remoteAccess.openLinkTitle")}><p>{t("remoteAccess.linkHint")}</p><Button variant="secondary" size="sm" onClick={() => onOpen("claude-link")}>{t("remoteAccess.openClaude")}<ArrowSquareOut size={14} aria-hidden="true" /></Button></Step>
            <Step title={t("remoteAccess.press")}><Press path={[t("remoteAccess.pathContinue"), t("remoteAccess.pathAdd"), t("remoteAccess.pathConnect")]} /></Step>
          </>}
          {guide === "chatgpt" && <>
            <Step title={t("remoteAccess.openChatTitle")}>{chatCopyStatus !== "pending" && <p>{t(chatCopyStatus === "failed" ? "remoteAccess.copyFailedHint" : "remoteAccess.copiedHint")}</p>}<Button variant="secondary" size="sm" onClick={() => onOpen("chatgpt")}>{t("remoteAccess.openChat")}<ArrowSquareOut size={14} aria-hidden="true" /></Button></Step>
            <Step title={t("remoteAccess.press")}><Press path={["+", t("remoteAccess.pathCustom")]} /></Step>
            <Step title={t("remoteAccess.fillIn")}><dl><dt>{t("remoteAccess.fieldName")}</dt><dd>{t("remoteAccess.productName")}</dd><dt>{t("remoteAccess.fieldServerUrl")}</dt><dd>{t("remoteAccess.pasteLink")}</dd></dl></Step>
            <Step title={t("remoteAccess.finish")}><Press path={[t("remoteAccess.pathUnderstand"), t("remoteAccess.pathCreate")]} /></Step>
          </>}
          {guide === "other" && <>
            <Step title={t("remoteAccess.appSettings")}><Press path={[t("remoteAccess.pathConnectors"), t("remoteAccess.pathAddConnector")]} /></Step>
            <Step title={t("remoteAccess.pasteLink")}><span className="remote-guide-link"><code>{relayUrl}</code>{copyButton(relayUrl, t("remoteAccess.copy"))}</span></Step>
          </>}
          {guide === "work" && <>
            <Step title={t("remoteAccess.askOwner")}><div className="guide-message" style={{ whiteSpace: "pre-line" }}>{message}</div>{copyButton(message, t("remoteAccess.copyMessage"))}</Step>
            <Step title={t("remoteAccess.workConnect")}><Press path={[t("remoteAccess.pathConnectors"), t("remoteAccess.pathConnect")]} /></Step>
          </>}
          <Step title={t("remoteAccess.allowStep")}>{guide === "claude" && <p>{t("remoteAccess.allowHint")}</p>}</Step>
        </ol>
        <div className="guide-foot">
          {guide.startsWith("claude") && <span className="guide-links">
            <button type="button" className="claude-at-work" onClick={() => onGuide("work")}>{t("remoteAccess.workLink")}</button>
            {guide === "claude" && <button type="button" className="claude-at-work" onClick={() => onGuide("claude-link")}>{t("remoteAccess.findLink")}</button>}
          </span>}
          {guide === "chatgpt" && <p>{t("remoteAccess.chatHintShort")}</p>}
          {guide === "work" && <p>{t("remoteAccess.workHint")}</p>}
          {guide === "other" && <p>{t("remoteAccess.otherHint")}</p>}
          <Button variant={guide.startsWith("claude") || guide === "chatgpt" ? "secondary" : "primary"} onClick={onClose}>{t("remoteAccess.done")}</Button>
        </div>
      </div>
    </div>
  );
}

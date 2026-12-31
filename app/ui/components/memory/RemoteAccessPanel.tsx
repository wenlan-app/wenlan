// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { CaretDown, DotsThree, Plus } from "@phosphor-icons/react";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import {
  clipboardWrite, testRemoteMcpConnection, type RemoteConnectionTest,
} from "../../lib/tauri";
import { setPendingPairingCode } from "../../lib/pairingLink";
import { classifyPairingCode } from "../../lib/pairingCode";
import { Button, Field, Input, SectionHeader, SettingRow, StatusChip } from "./settings/primitives";
import {
  Disclosure, InlineConfirm, RemoteErrorMessage, errorText, secondaryText,
} from "./remoteAccessParts";
import { ConnectedApps, useConnectedGrants } from "./RemoteAccessApps";
import { ConnectGuide } from "./ConnectGuide";
import { RemoteScopeChooser } from "./RemoteScopeChooser";
import { scopeLabel, wholeLibrary, type RemoteScope } from "./remoteScope";
import { useRemoteAccess } from "./useRemoteAccess";
import { clientIdentity } from "../../lib/remoteClient";
import { relativeTime } from "../../lib/relativeTime";

/** The key is offered a renewal this long before it ends. */
const EXPIRY_WARNING_MS = 14 * 24 * 60 * 60 * 1000;

type Confirming =
  | { kind: "renew" }
  | { kind: "choose" }
  | { kind: "change"; scope: RemoteScope };

/** Claude's documented link that opens "Add custom connector" already filled in. */
export function claudeAddConnectorUrl(relayUrl: string): string {
  const params = new URLSearchParams({ modal: "add-custom-connector", connectorName: "Wenlan", connectorUrl: relayUrl });
  return `https://claude.ai/customize/connectors?${params.toString()}`;
}

/** ChatGPT has no link that fills in a connector, so Wenlan copies the link and opens the Plugins page, where "Add custom MCP server" lives. */
export const CHATGPT_URL = "https://chatgpt.com/plugins";

function useNow(intervalMs: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), intervalMs);
    return () => window.clearInterval(timer);
  }, [intervalMs]);
  return now;
}

/**
 * Web access: let a web or phone AI app, like Claude or ChatGPT, search the
 * whole library or one Space of it. Turning it on is one question; each app is
 * allowed separately, in the approval dialog that opens from its own link.
 */
export function RemoteAccessPanel({ currentSpace }: { currentSpace?: string }) {
  const { t, i18n } = useTranslation();
  const language = i18n.resolvedLanguage ?? i18n.language;
  const remote = useRemoteAccess({ currentSpace });
  const { status, profile, spaces, connected, relayUrl, isOn, pendingDisconnect, ready, nativeReadFailed, nativeLoading, queryError, scope } = remote;
  const now = useNow(60_000);
  const [confirming, setConfirming] = useState<Confirming | null>(null);
  // The switch was flipped on while Spaces exist: the one question is showing,
  // and nothing is turned on until it is answered.
  const [choosing, setChoosing] = useState(false);
  // The "Other apps" guide, and the button that opened it (which gets focus back).
  const [guide, setGuide] = useState<"claude" | "claude-link" | "chatgpt" | "other" | "work" | null>(null);
  const guideOpener = useRef<HTMLElement | null>(null);
  const [chatgptOpened, setChatgptOpened] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const [managed, setManaged] = useState<"claude" | "chatgpt" | "other" | null>(null);
  const grants = useConnectedGrants(profile?.revision, Boolean(profile?.enabled && connected && profile.credential_expires_at && profile.credential_expires_at > now));
  const [probe, setProbe] = useState<RemoteConnectionTest | null>(null);

  const spaceExists = (target: RemoteScope) => target.kind === "wholeLibrary" || spaces.some((item) => item.name === target.name);
  const expiresAt = profile?.enabled ? profile.credential_expires_at : null;
  const ended = expiresAt !== null && expiresAt !== undefined && expiresAt <= now;
  const expiringSoon = expiresAt !== null && expiresAt !== undefined && !ended && expiresAt - now <= EXPIRY_WARNING_MS;
  const stuck = status?.status === "error" && !profile?.enabled;
  const pendingStop = status?.status === "error" && status.pending_stop === true;
  const offReasonMessage = status?.status === "off" && status.reason === "sidecar_missing"
    ? t("remoteAccess.offSidecarMissing")
    : status?.status === "off" && status.reason === "scratch_data_directory"
      ? t("remoteAccess.offScratchDataDirectory")
      : null;
  const retryReasonMessage = status?.status === "starting" && status.retry_reason === "authorization_rejected"
    ? t("remoteAccess.authorizationRejected")
    : null;
  const spacesFailed = !nativeReadFailed && Boolean(queryError);
  const revision = profile?.revision;

  // A different saved state is a different situation: forget stale answers.
  useEffect(() => {
    setConfirming(null);
    setProbe(null);
  }, [revision]);

  const action = useMutation({
    mutationFn: (operation: () => Promise<void>) => operation(),
    onSettled: () => remote.refresh(),
  });
  // The guide only makes sense while there is a link to give.
  const guideAvailable = connected && Boolean(relayUrl);
  useEffect(() => { if (!guideAvailable) setGuide(null); }, [guideAvailable]);
  // Once it is on (or the question is no longer needed), there is nothing left to ask.
  useEffect(() => { if (isOn) setChoosing(false); }, [isOn]);
  const busy = action.isPending;
  const run = (operation: () => Promise<void>) => { action.reset(); action.mutate(operation); };

  const turnOn = (target: RemoteScope) => run(async () => {
    if (!ready || pendingDisconnect || pendingStop || !spaceExists(target)) return;
    await remote.switchOn(target);
  });
  const turnOff = () => run(async () => { await remote.stop(); setConfirming(null); });
  // The same scope again. A Space that is gone is never swapped for another
  // one or widened: Web access turns off and asks again.
  const turnOnAgain = () => run(async () => {
    await remote.stop();
    if (scope && spaceExists(scope)) await remote.switchOn(scope);
    else setChoosing(true);
  });
  const changeScope = (target: RemoteScope) => run(async () => {
    await remote.stop();
    await remote.switchOn(target);
    setConfirming(null);
  });
  const renew = () => run(async () => { await remote.renew(profile!.revision); setConfirming(null); });
  const testConnection = () => run(async () => {
    setProbe(null);
    setProbe(await testRemoteMcpConnection());
  });
  const addToClaude = (url: string, byLink: boolean) => run(async () => { await openExternal(byLink ? claudeAddConnectorUrl(url) : "https://claude.ai/"); });
  const addToChatGPT = (url: string) => run(async () => {
    setChatgptOpened(false);
    await clipboardWrite(url);
    setChatgptOpened(true);
    await openExternal(CHATGPT_URL);
  });

  const stopButton = (
    <Button variant="secondary" size="sm" disabled={busy} onClick={() => run(async () => { await remote.stop(); })}>
      {t("remoteAccess.stopAccess")}
    </Button>
  );

  // The switch itself says loading, saving or unavailable; the body adds the rest.
  let body: React.ReactNode = null;
  if (nativeLoading) {
    body = null;
  } else if (nativeReadFailed) {
    // The saved settings could not be read, so nothing here may look like permission to turn on.
    body = <div className="space-y-2"><RemoteErrorMessage error={queryError} />{stopButton}</div>;
  } else if (pendingDisconnect) {
    body = (
      <div className="space-y-2">
        <p role="status" className={secondaryText}>{t("remoteAccess.disconnectPending")}</p>
        <Button variant="secondary" size="sm" disabled={busy} onClick={() => run(async () => { await remote.stop(); })}>
          {t("remoteAccess.retryDisconnect")}
        </Button>
      </div>
    );
  } else if (pendingStop) {
    body = (
      <div role="status" className="space-y-2">
        <p className={secondaryText}>{t("remoteAccess.stopPending")}</p>
        {stopButton}
      </div>
    );
  } else if (stuck && status?.status === "error") {
    body = <div className="space-y-2"><RemoteErrorMessage error={status.error} />{stopButton}</div>;
  } else if (!isOn) {
    body = choosing
      ? spacesFailed
        ? <RemoteErrorMessage error={queryError} />
        : <RemoteScopeChooser spaces={spaces} defaultSpace={remote.defaultSpace} busy={busy} disabled={!ready} onChoose={turnOn} />
      : offReasonMessage ? <p role="status" className={secondaryText}>{offReasonMessage}</p> : null;
  } else if (ended) {
    body = (
      <div className="min-w-0 space-y-3">
        <div role="status" className="space-y-2 rounded border border-[var(--mem-status-warning-border)] bg-[var(--mem-status-warning-bg)] p-3 text-sm text-[var(--mem-status-warning-text)]">
          <p className="break-words">{t("remoteAccess.endedBanner", { date: new Date(expiresAt!).toLocaleDateString(language) })}</p>
          <div className="flex flex-wrap gap-2">
            <Button variant="primary" size="sm" loading={busy} disabled={!ready} onClick={turnOnAgain}>{t("remoteAccess.turnOnAgain")}</Button>
            <Button variant="secondary" size="sm" disabled={busy} onClick={() => run(async () => { await remote.stop(); })}>{t("remoteAccess.turnOff")}</Button>
          </div>
        </div>
      </div>
    );
  } else {
    const failed = status?.status === "error";
    body = (
      <div className="min-w-0 space-y-6">
        <div className="min-w-0 space-y-3">
          <div className="web-status">
            {connected && <span className="web-status-on">{t("remoteAccess.on")}</span>}
            {status?.status === "starting" && <StatusChip state={{ kind: "probing" }} label={t("remoteAccess.statusConnecting")} />}
            {!connected && status?.status === "off" && <StatusChip state={{ kind: "idle" }} label={t("remoteAccess.statusOff")} />}
            {profile && <button type="button" className="web-status-scope" disabled={busy || spacesFailed || !ready || (scope?.kind === "wholeLibrary" && spaces.length === 0)} aria-label={t("remoteAccess.changeSpace")} onClick={() => setConfirming({ kind: "choose" })}>{scopeLabel(t, profile.space)}<CaretDown size={12} aria-hidden="true" /></button>}
            <button type="button" className="web-status-more" aria-label={t("remoteAccess.more")} aria-expanded={moreOpen} onClick={() => setMoreOpen(!moreOpen)}><DotsThree size={20} weight="bold" aria-hidden="true" /></button>
          </div>

          {moreOpen && <div className="flex flex-wrap gap-2">
            {profile?.enabled && <Button variant="ghost" size="sm" disabled={busy || !ready} onClick={() => run(async () => { await remote.reconnect(profile.revision); })}>{t("remoteAccess.reconnect")}</Button>}
            {connected && <Button variant="ghost" size="sm" disabled={busy} onClick={testConnection}>{t("remoteAccess.testConnection")}</Button>}
          </div>}
          {offReasonMessage && <p role="status" className={secondaryText}>{offReasonMessage}</p>}
          {retryReasonMessage && <p role="status" className={secondaryText}>{retryReasonMessage}</p>}
          {failed && <><RemoteErrorMessage error={status.error} />{stopButton}</>}

          {expiringSoon && (
            <div role="status" className="space-y-2 rounded border border-[var(--mem-status-warning-border)] bg-[var(--mem-status-warning-bg)] p-3 text-sm text-[var(--mem-status-warning-text)]">
              <p className="break-words">{t("remoteAccess.expiringSoon", { date: new Date(expiresAt!).toLocaleDateString(language) })}</p>
              {confirming?.kind === "renew"
                ? <InlineConfirm message={t("remoteAccess.renewConfirm")} confirmLabel={t("remoteAccess.renew")} busy={busy}
                    onConfirm={renew} onCancel={() => setConfirming(null)} />
                : <Button variant="secondary" size="sm" disabled={busy} onClick={() => setConfirming({ kind: "renew" })}>{t("remoteAccess.renew")}</Button>}
            </div>
          )}

          {probe?.ok && <p role="status" className={secondaryText}>{t("remoteAccess.testOk", { ms: probe.latency_ms ?? "?" })}</p>}
          {probe && !probe.ok && (
            <div className="space-y-1">
              <p role="alert" className={errorText}>{t("remoteAccess.connectionFailed")}</p>
              {probe.error && <Disclosure label={t("remoteAccess.details")}><p className="text-xs break-words text-[var(--mem-text-secondary)]">{probe.error}</p></Disclosure>}
            </div>
          )}

          {confirming?.kind === "choose" && (
            <div className="min-w-0 space-y-2">
              <RemoteScopeChooser spaces={spaces} defaultSpace={remote.defaultSpace} current={scope} busy={busy}
                onChoose={(target) => setConfirming({ kind: "change", scope: target })} />
              <Button variant="ghost" size="sm" onClick={() => setConfirming(null)}>{t("remoteAccess.cancel")}</Button>
            </div>
          )}
          {confirming?.kind === "change" && (
            <InlineConfirm message={confirming.scope.kind === "wholeLibrary"
              ? t("remoteAccess.changeConfirmWholeLibrary")
              : t("remoteAccess.changeConfirm", { space: confirming.scope.name })} confirmLabel={t("remoteAccess.change")}
              busy={busy} onConfirm={() => changeScope(confirming.scope)} onCancel={() => setConfirming(null)} />
          )}
        </div>

        {connected && grants.error && <div className="space-y-2"><RemoteErrorMessage error={grants.error} /><Button variant="secondary" size="sm" onClick={() => { void grants.refetch(); }}>{t("remoteAccess.refreshGrants")}</Button></div>}
        {connected && relayUrl && (
          <div className="min-w-0 space-y-3">
            <div className="app-tiles">
              {(["claude", "chatgpt", "other"] as const).map((id) => {
                const name = id === "claude" ? "Claude" : id === "chatgpt" ? "ChatGPT" : t("remoteAccess.otherApps");
                const matches = grants.data?.items.filter((grant) => {
                  const identity = clientIdentity({ knownClient: grant.knownClient, redirectHost: grant.redirectHost });
                  return id === "other" ? identity.kind !== "known" || (identity.name !== "Claude" && identity.name !== "ChatGPT") : identity.kind === "known" && identity.name.toLowerCase() === id;
                }) ?? [];
                const activeGrants = matches.filter((grant) => grant.status === "active");
                const active = activeGrants.length > 0;
                const lastUsed = activeGrants.reduce<number | null>((latest, grant) =>
                  typeof grant.lastUsedAt === "number" && (latest === null || grant.lastUsedAt > latest) ? grant.lastUsedAt : latest, null);
                const unknown = !grants.data || Boolean(grants.data.cursor);
                const canManage = matches.length > 0 || unknown;
                return <div key={id} className="app-tile" data-on={active ? "true" : undefined}>
                  <span className="app-tile-name">{name}</span>
                  <span className="app-tile-state">{active ? id === "other" ? t("remoteAccess.connectedCount", { count: activeGrants.length }) : <>{t(activeGrants.some((grant) => grant.access === "write") ? "remoteAccess.accessTagWrite" : "remoteAccess.accessTagQuery")}<br />{lastUsed === null ? t("remoteAccess.notUsed") : t("remoteAccess.cardUsed", { when: relativeTime(lastUsed / 1000, t, language) })}</> : grants.error ? t("remoteAccess.connectionFailed") : unknown ? t("remoteAccess.checkConnections") : t("remoteAccess.notConnected")}</span>
                  <button type="button" className="app-tile-do" aria-label={canManage ? t("remoteAccess.manage", { app: name }) : t("remoteAccess.addApp", { app: name })} onClick={(event) => {
                    if (canManage) setManaged(managed === id ? null : id);
                    else { guideOpener.current = event.currentTarget; setGuide(id); }
                  }}>{canManage ? t("remoteAccess.manageShort") : <><Plus size={13} weight="bold" aria-hidden="true" />{t("remoteAccess.addShort")}</>}</button>
                </div>;
              })}
            </div>
            {managed && <div className="space-y-3">
              <Button variant="secondary" size="sm" onClick={(event) => { guideOpener.current = event.currentTarget; setGuide(managed); }}>{t("remoteAccess.addApp", { app: managed === "claude" ? "Claude" : managed === "chatgpt" ? "ChatGPT" : t("remoteAccess.otherApps") })}</Button>
              {profile?.enabled && Boolean(profile.credential_expires_at) && <ConnectedApps key={profile.revision + managed} revision={profile.revision} app={managed} />}
            </div>}
            {chatgptOpened && <p role="status" className={secondaryText}>{t("remoteAccess.chatgptHint")}</p>}
          </div>
        )}
        {connected && !relayUrl && profile?.enabled && Boolean(profile.credential_expires_at) && (
          <Disclosure label={t("remoteAccess.connections")}><ConnectedApps key={profile.revision} revision={profile.revision} /></Disclosure>
        )}
      </div>
    );
  }

  // The switch cannot be flipped on while the saved state is unreadable, a
  // disconnect is unfinished or an error is stuck: those only offer Stop.
  // Turning on needs the Spaces, so the switch waits for them instead of ignoring a click.
  const loading = nativeLoading || (!isOn && !ready && !nativeReadFailed && !spacesFailed);
  const cannotTurnOn = nativeReadFailed || (!isOn && (pendingDisconnect || pendingStop || stuck));
  const onToggle = () => {
    // Off is one click: a switch that asks again is a switch that feels stuck.
    if (isOn) {
      turnOff();
    } else if (choosing) {
      setChoosing(false);
    } else if (spacesFailed) {
      setChoosing(true);
    } else if (ready && !pendingDisconnect && !pendingStop) {
      // With no Space to pick, the whole library is the only choice.
      if (spaces.length === 0) turnOn(wholeLibrary);
      else setChoosing(true);
    }
  };
  const showCodeEntry = !nativeLoading && !nativeReadFailed && !pendingDisconnect && !pendingStop && !stuck && !ended;
  const actionError = action.error ? <RemoteErrorMessage error={action.error} /> : null;
  const hasContent = Boolean(body || actionError || showCodeEntry);

  return (
    <div className="min-w-0 space-y-4" style={{ fontFamily: "var(--mem-font-body)", color: "var(--mem-text)" }}>
      <SectionHeader label={t("remoteAccess.screenTitle")} />
      <div className="min-w-0">
        {/* The intro also says, once, that requests and results go through the relay. */}
        <SettingRow
          title={t("remoteAccess.screenIntro")}
          description={t("remoteAccess.screenRelay")}
          enabled={isOn || choosing}
          onToggle={onToggle}
          valueUnknown={loading || cannotTurnOn || busy}
          unknownState={loading ? "loading" : cannotTurnOn ? "unavailable" : "saving"}
        />
        {hasContent && (
          <div className="min-w-0 px-5 py-4 space-y-6">
            {body}
            {actionError}
            {showCodeEntry && <CodeEntry />}
          </div>
        )}
      </div>
      {guide && relayUrl && guideAvailable && (
        <ConnectGuide guide={guide} relayUrl={relayUrl} returnFocus={guideOpener.current} onGuide={setGuide} onClose={() => setGuide(null)}
          onOpen={(app) => (app === "chatgpt" ? addToChatGPT(relayUrl) : addToClaude(relayUrl, app === "claude-link"))} />
      )}
    </div>
  );
}

/** For when the browser's link did not open Wenlan: type what the page shows. */
function CodeEntry() {
  const { t } = useTranslation();
  const id = useId();
  const [value, setValue] = useState("");
  const classified = classifyPairingCode(value);
  const invalid = value.trim() !== "" && classified.kind === "invalid";
  return (
    <div>
      <Disclosure label={t("remoteAccess.haveCode")}>
        <form className="space-y-3 max-w-sm" onSubmit={(event) => {
          event.preventDefault();
          if (classified.kind === "invalid") return;
          // The approval dialog does the rest, the same as for a link.
          setPendingPairingCode(classified.code);
          setValue("");
        }}>
          <p className={secondaryText}>{t("remoteAccess.codeHint")}</p>
          <Field label={t("remoteAccess.pairingCode")} htmlFor={id} error={invalid ? t("remoteAccess.codeInvalid") : undefined}>
            <Input value={value} invalid={invalid} mono maxLength={80} autoComplete="off" spellCheck={false}
              onChange={(event) => setValue(event.target.value)} />
          </Field>
          <Button type="submit" variant="secondary" size="sm" disabled={classified.kind === "invalid"}>{t("remoteAccess.inspectPairing")}</Button>
        </form>
      </Disclosure>
    </div>
  );
}

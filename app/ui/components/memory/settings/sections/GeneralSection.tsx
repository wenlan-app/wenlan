// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { pickFolder } from "../../../../lib/pickFolder";
import { useTranslation } from "react-i18next";
import {
  getProfile,
  updateProfile,
  setAvatar,
  removeAvatar,
  setSetupCompleted,
  isRunAtLoginEnabled,
  setRunAtLogin,
  getTelemetryStatus,
  setTelemetryEnabled,
  getOpenIn,
  setOpenIn,
  exportPagesAsOkf,
  getKnowledgePath,
  getIndexStatus,
  openFile,
  daemonErrorMessage,
  isOkfExportDaemonTooOld,
  setUiLanguage,
  clipboardWrite,
} from "../../../../lib/tauri";
import {
  readStoredLocalePreference,
  setLocalePreference,
  type StoredLocale,
} from "../../../../i18n";
import {
  WebCommandNote,
  Button,
  ConfirmActionButton,
  Input,
  Select,
  SettingRow,
} from "../primitives";
import { SettingsGroup } from "../SettingsView";
import ProfileAvatar from "../../ProfileAvatar";
import { AccountPicture } from "./AccountPicture";
import { isKnown, useGithubSignIn } from "./accountQueries";
import { replayPageTour, usePageTourState } from "../../../onboarding/PageTour";
import { resetTabIntros } from "../../../onboarding/TabIntro";
import { isWebBuild } from "../../../../web/runtime";
import { isTeamMemberMode } from "../../../../web/team";
import { formatLocaleDate } from "../../../../lib/dateFormat";

interface ProfileUpdateFields {
  name?: string;
  displayName?: string;
  bio?: string;
}

function ProfileSettingsBlock() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: profile } = useQuery({
    queryKey: ["profile"],
    queryFn: getProfile,
  });
  const { data: signIn } = useGithubSignIn(60_000);
  const [nameDraft, setNameDraft] = useState("");

  const displayName = profile?.display_name || profile?.name || "";

  useEffect(() => {
    setNameDraft(displayName);
  }, [displayName]);

  const profileMutation = useMutation({
    mutationFn: (fields: ProfileUpdateFields) => {
      if (!profile) return Promise.resolve();
      return updateProfile(profile.id, fields.name, fields.displayName, undefined, fields.bio);
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["profile"] }),
  });

  const avatarMutation = useMutation({
    mutationFn: (path: string) => setAvatar(path),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["profile"] }),
  });

  const removeAvatarMutation = useMutation({
    mutationFn: removeAvatar,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["profile"] }),
  });

  const saveName = () => {
    if (!profile) return;
    const next = nameDraft.trim();
    const current = displayName.trim();
    if (!next || next === current) {
      setNameDraft(displayName);
      return;
    }
    profileMutation.mutate({ name: next, displayName: next });
  };

  const handlePickAvatar = async () => {
    const selected = await open({
      title: t("settings.profile.choosePhoto"),
      filters: [{ name: t("settings.profile.images"), extensions: ["png", "jpg", "jpeg", "webp", "gif"] }],
    });
    if (typeof selected === "string") {
      avatarMutation.mutate(selected);
    }
  };

  if (!profile) return null;

  return (
    <SettingsGroup heading={t("settings.profile.label")} className="mem-fade-up" style={{ animationDelay: "0ms" }}>
        {/* The photo is a file on this computer: a browser has no picker that
            can give the daemon its path, and the daemon has no upload route,
            so the owner's web build leaves the row out. */}
        {!isWebBuild() && (
        <div className="settings-profile-row px-5 py-4">
          <div className="settings-profile-row-content flex items-start justify-between gap-4">
            <div className="min-w-0">
              <div style={{ fontFamily: "var(--mem-font-body)", fontSize: "var(--mem-text-md)", fontWeight: 500, color: "var(--mem-text)" }}>
                {t("settings.profile.photo")}
              </div>
            </div>
            <div className="settings-profile-controls flex items-center gap-2">
              {profile.avatar_path || !isKnown(signIn) ? (
                <ProfileAvatar
                  avatarPath={profile.avatar_path}
                  displayName={displayName}
                  size={32}
                  fontSize={13}
                />
              ) : (
                <AccountPicture signIn={signIn} size={32} />
              )}
              <Button variant="secondary" size="sm" onClick={handlePickAvatar}>
                {t("settings.profile.changePhoto")}
              </Button>
              {profile.avatar_path && (
                <Button variant="ghost" size="sm" onClick={() => removeAvatarMutation.mutate()}>
                  {t("settings.profile.removePhoto")}
                </Button>
              )}
            </div>
          </div>
        </div>
        )}
        <div className="settings-profile-row px-5 py-4">
          <div className="settings-profile-row-content flex items-start justify-between gap-4">
            <div className="min-w-0">
              <div style={{ fontFamily: "var(--mem-font-body)", fontSize: "var(--mem-text-md)", fontWeight: 500, color: "var(--mem-text)" }}>
                {t("settings.profile.displayName")}
              </div>
              <p className="settings-profile-hint">{t("sharing.displayNameHint")}</p>
            </div>
            <div>
              <Input
                aria-label={t("settings.profile.displayName")}
                value={nameDraft}
                onChange={(event) => setNameDraft(event.target.value)}
                onBlur={saveName}
                onKeyDown={(event) => {
                  if (event.key === "Enter") event.currentTarget.blur();
                  if (event.key === "Escape") {
                    setNameDraft(displayName);
                    event.currentTarget.blur();
                  }
                }}
                size={Math.min(24, Math.max(6, nameDraft.length))}
                className="settings-profile-input settings-profile-input-inline"
              />
            </div>
          </div>
        </div>
    </SettingsGroup>
  );
}

/**
 * The sentence a rejected Tauri command carries, or `null` when there is no
 * error to show.
 *
 * A command declared `Result<_, String>` rejects with the bare string, so the
 * common case is not an `Error` at all. Anything else that is not a non-empty
 * string is deliberately dropped rather than rendered as `[object Object]` or
 * an empty red line: a row that shows an unreadable error is worse than a row
 * that shows none, because it claims to be telling the user something.
 */
function errorMessage(error: unknown): string | null {
  if (typeof error === "string") return error.trim() || null;
  if (error instanceof Error) return error.message.trim() || null;
  return null;
}

function LanguageSettingRow() {
  const { t } = useTranslation();
  const [languagePreference, setLanguagePreference] = useState<StoredLocale>(
    () => readStoredLocalePreference(),
  );
  return (
    <SettingRow
      title={t("settings.language.label")}
      description=""
      control={
        <div className="w-fit shrink-0">
          <Select
            size="sm"
            aria-label={t("settings.language.label")}
            value={languagePreference}
            onChange={(event) => {
              const nextPreference = event.currentTarget.value as StoredLocale;
              setLanguagePreference(nextPreference);
              void setLocalePreference(nextPreference).then((language) => {
                if (isWebBuild()) return setUiLanguage(language);
              }).catch(() => {});
            }}
          >
            <option value="system">{t("settings.language.system")}</option>
            <option value="en">{t("settings.language.english")}</option>
            <option value="zh-Hans">{t("settings.language.simplifiedChinese")}</option>
            <option value="zh-Hant">{t("settings.language.traditionalChinese")}</option>
          </Select>
        </div>
      }
    />
  );
}

/** A team member's General: only the language row (their own browser). */
function TeamMemberGeneralSection() {
  const { t } = useTranslation();
  return (
    <SettingsGroup heading={t("settings.general.appSection")} className="mem-fade-up" style={{ animationDelay: "0ms" }}>
      <LanguageSettingRow />
    </SettingsGroup>
  );
}

export default function GeneralSection() {
  return isTeamMemberMode() ? <TeamMemberGeneralSection /> : <OwnerGeneralSection />;
}

/** The owner's General, in the app and in the owner's web build. Rows that
 *  need this computer's OS (login items, a file picker) say to use the app
 *  there instead of offering a control that cannot work. */
function OwnerGeneralSection() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const web = isWebBuild();

  // ── Run at login ───────────────────────────────────────────────────
  const runAtLoginQuery = useQuery({
    queryKey: ["runAtLogin"],
    queryFn: isRunAtLoginEnabled,
    enabled: !web,
  });
  // `is_run_at_login_enabled` errors when launchctl could not be read, rather
  // than answering `false`. Rendering that as an off toggle would tell the
  // user the feature is disabled while launchd may still start Wenlan every
  // boot, so the row says it could not be read instead.
  const runAtLoginUnreadable = runAtLoginQuery.isError;
  const runAtLoginMutation = useMutation({
    mutationFn: setRunAtLogin,
    onSuccess: () => runAtLoginQuery.refetch(),
  });
  // `set_run_at_login` refuses the handover when it could not confirm that
  // Wenlan's own daemon stopped: registering launchd against a port the old
  // daemon still holds makes two owners. The refusal names which of the two
  // happened and what to do about it, and that sentence only exists in the
  // rejected `invoke` promise -- without this the toggle just fails to move
  // and the user is told nothing. `useMutation` clears `error` on the next
  // `mutate`, so a successful retry removes the line.
  const runAtLoginRefusal = errorMessage(runAtLoginMutation.error);
  // The value THIS read produced, or `undefined` when the current read did not
  // succeed.
  //
  // Round 5, D2. This used to be `runAtLoginQuery.data`, and `data ===
  // undefined` answers a strictly narrower question than the one the row needs:
  // it distinguishes "no value has ever been cached" from "a boolean is
  // cached", NOT "the current read succeeded" from "the current read failed".
  // React Query RETAINS the last `data` across a failed refetch, so the
  // reachable state `data === false, isError === true` painted an enabled,
  // left-positioned "off" switch — a claim about launchd from an earlier
  // instant — beside the very notice saying the state could not be read. A
  // screen reader heard "not pressed", and a click computed `mutate(true)` from
  // that stale reading (symmetrically, a retained `true` sent `mutate(false)`).
  // `isSuccess` is the status of the LATEST read, so a failed refresh drops the
  // row back to unknown instead of quietly re-asserting the old answer.
  const runAtLoginState = runAtLoginQuery.isSuccess ? runAtLoginQuery.data : undefined;
  // Both failures can be live at once -- the state went unreadable AND a
  // handover was refused -- and they say different things. Joined rather than
  // ranked, because the refusal is the half that names the remedy.
  const runAtLoginProblem =
    [
      runAtLoginUnreadable ? t("settings.general.runAtLoginUnreadable") : null,
      runAtLoginRefusal,
    ]
      .filter(Boolean)
      .join(" ") || null;

  // Product telemetry is daemon-owned and opt-in. Until the latest read has
  // succeeded with an available daemon, the switch must not paint an off
  // state or derive a write from a value nobody measured.
  const telemetryQuery = useQuery({
    queryKey: ["telemetryStatus"],
    queryFn: getTelemetryStatus,
  });
  const telemetryStatus = telemetryQuery.isSuccess ? telemetryQuery.data : undefined;
  const telemetryAvailable = telemetryStatus?.available === true;
  const telemetryUnreadable = telemetryQuery.isError;
  const telemetryUnavailable = telemetryStatus?.available === false;
  const telemetryMutation = useMutation({
    mutationFn: setTelemetryEnabled,
    onSettled: async () => {
      // The PUT response is useful for the immediate path, but a fresh GET is
      // the authoritative reload. This also makes a failed save visible as
      // the daemon's actual state rather than a client-side optimistic guess.
      await telemetryQuery.refetch();
    },
  });
  const telemetryProblem = telemetryUnreadable
    ? t("settings.general.telemetryReadFailed")
    : telemetryUnavailable
      ? t("settings.general.telemetryUnavailable")
      : null;
  const telemetrySaveError = telemetryMutation.isError
    ? t("settings.general.telemetrySaveFailed")
    : null;
  const telemetryUnknown =
    telemetryStatus === undefined || (!telemetryAvailable && !telemetryStatus.enabled) || telemetryMutation.isPending;
  const telemetryPending =
    telemetryAvailable && telemetryStatus.enabled && telemetryStatus.pending_operations > 0
      ? t("settings.general.telemetryPending", {
          count: telemetryStatus.pending_operations,
        })
      : null;

  const openInQuery = useQuery({
    queryKey: ["openIn"],
    queryFn: getOpenIn,
  });
  const openInState = openInQuery.isSuccess ? openInQuery.data ?? "auto" : undefined;
  const openInMutation = useMutation({
    mutationFn: (openIn: "auto" | "app" | "web") => setOpenIn(openIn),
    onSettled: () => openInQuery.refetch(),
  });

  return (
    <>
      <ProfileSettingsBlock />
      <SettingsGroup heading={t("settings.general.appSection")} className="mem-fade-up" style={{ animationDelay: "0ms" }}>
          <LanguageSettingRow />
          <SettingRow
            title={t("settings.general.openInTitle")}
            description=""
            details={t("settings.general.openInDescription")}
            error={openInQuery.isError
              ? t("settings.general.openInReadFailed")
              : openInMutation.isError
                ? t("settings.general.openInSaveFailed")
                : null}
            control={openInState === undefined ? (
              <span role="status" aria-label={t("settings.general.openInTitle")}>
                {openInQuery.isError ? t("settings.general.openInUnavailable") : t("settings.general.openInLoading")}
              </span>
            ) : (
              <div className="w-fit shrink-0">
                <Select
                  size="sm"
                  aria-label={t("settings.general.openInTitle")}
                  value={openInState}
                  disabled={openInMutation.isPending}
                  onChange={(event) => openInMutation.mutate(event.currentTarget.value as "auto" | "app" | "web")}
                >
                  <option value="auto">{t("settings.general.openInAuto")}</option>
                  <option value="app">{t("settings.general.openInApp")}</option>
                  <option value="web">{t("settings.general.openInWeb")}</option>
                </Select>
              </div>
            )}
          />
          {web ? (
            <SettingRow
              title={t("settings.general.runAtLoginTitle")}
              description=""
              details={t("settings.general.runAtLoginDescription")}
              control={<WebCommandNote i18nKey="settings.web.runAtLogin" command="wenlan start" />}
            />
          ) : (
            <SettingRow
              title={t("settings.general.runAtLoginTitle")}
              description=""
              details={t("settings.general.runAtLoginDescription")}
              enabled={runAtLoginState ?? false}
              // Not measured is not `false`, and a value left over from a read
              // that has since FAILED is not measured either. Without this the
              // row paints the switch off -- a claim about launchd nobody read,
              // or read at some earlier instant -- and the click below computes
              // its new value from that same fiction.
              valueUnknown={runAtLoginState === undefined}
              unknownState={runAtLoginUnreadable ? "unavailable" : "loading"}
              onToggle={() => {
                // `!(undefined ?? false)` is `true` whatever launchd actually
                // holds, so an unread state must not reach `mutate` even if the
                // disabled control were somehow activated. The measurement, not
                // the widget, is what makes this action safe.
                if (runAtLoginState === undefined) return;
                runAtLoginMutation.mutate(!runAtLoginState);
              }}
              // Both sentences, when there are both. These are independent
              // failures -- the state became unreadable AND one attempt to
              // change it was refused -- and showing only the first drops the
              // one that names what to actually do about it.
              error={runAtLoginProblem}
            />
          )}
          <SettingRow
            title={t("settings.general.telemetryTitle")}
            description=""
            details={t("settings.general.telemetryDescription")}
            detailsSummary={t("settings.general.telemetrySummary")}
            enabled={telemetryStatus?.enabled ?? false}
            valueUnknown={telemetryUnknown}
            unknownState={telemetryMutation.isPending
              ? "saving"
              : telemetryQuery.isPending
                ? "loading"
                : "unavailable"}
            onToggle={() => {
              if (telemetryMutation.isPending || !telemetryStatus) return;
              const nextEnabled = !telemetryStatus.enabled;
              // A kill switch or debug build blocks enabling collection, not
              // revoking persisted consent before the next normal launch.
              if (nextEnabled && !telemetryAvailable) return;
              telemetryMutation.mutate(nextEnabled);
            }}
            statusLine={telemetryPending}
            warning={telemetryProblem}
            error={telemetrySaveError}
          />
          {/* Re-run setup wizard — a proper row with an inline two-step
              confirm; data is preserved regardless. */}
          <SettingRow
            title={t("settings.general.rerunSetup")}
            description=""
            details={t("settings.general.rerunSetupConfirm")}
            control={web ? <WebCommandNote i18nKey="settings.web.setup" command="wenlan setup" /> : (
              <ConfirmActionButton
                variant="secondary"
                size="sm"
                confirmLabel={t("settings.agents.confirm")}
                cancelLabel={t("settings.agents.cancel")}
                onConfirm={async () => {
                  await setSetupCompleted(false);
                  queryClient.invalidateQueries({ queryKey: ["shouldShowWizard"] });
                }}
              >
                {t("settings.general.rerunSetupGo")}
              </ConfirmActionButton>
            )}
          />
          <PageTipsRow />
      </SettingsGroup>
      <LocalDataSettingsBlock />
      <ExportSettingsBlock />
    </>
  );
}

/** Brings the first-page tips back for the next page Wenlan writes. */
function PageTipsRow() {
  const { t } = useTranslation();
  const tour = usePageTourState();
  return (
    <SettingRow
      title={t("settings.general.pageTips")}
      description=""
      details={t("settings.general.pageTipsDetails")}
      statusLine={tour === "replay" ? t("settings.general.pageTipsQueued") : undefined}
      control={
        <Button
          variant="secondary"
          size="sm"
          disabled={tour === "replay"}
          onClick={() => {
            replayPageTour();
            resetTabIntros();
          }}
          data-testid="settings-page-tips-replay"
        >
          {t("settings.general.pageTipsGo")}
        </Button>
      }
    />
  );
}

function LocalDataSettingsBlock() {
  const { t, i18n } = useTranslation();
  const knowledgePathQuery = useQuery({
    queryKey: ["knowledgePath"],
    queryFn: getKnowledgePath,
  });
  const web = isWebBuild();
  // Only the latest read counts: a failed refresh keeps the last answer
  // cached, and an old backup failure must not be reported as the one now.
  const statusQuery = useQuery({
    queryKey: ["indexStatus"],
    queryFn: getIndexStatus,
    // The daemon is local and remains reachable while the machine is offline.
    networkMode: "always",
    // A backup can fail, or work again, while this page is open.
    refetchInterval: 60_000,
  });
  const dailyBackup = statusQuery.isSuccess ? statusQuery.data?.daily_backup : undefined;
  const dailyBackupLine = !dailyBackup
    ? undefined
    : dailyBackup.last_taken_at != null
      ? t("settings.general.dailyBackupFailed", {
          reason: dailyBackup.failure,
          date: formatLocaleDate(new Date(dailyBackup.last_taken_at * 1000), i18n.resolvedLanguage).label,
        })
      : t("settings.general.dailyBackupFailedNoneYet", { reason: dailyBackup.failure });
  const [copied, setCopied] = useState(false);
  const openFolderMutation = useMutation({ mutationFn: (path: string) => openFile(path) });
  const knowledgePath = typeof knowledgePathQuery.data === "string" && knowledgePathQuery.data.trim()
    ? knowledgePathQuery.data
    : undefined;
  const locationUnavailable = knowledgePathQuery.isError || (knowledgePathQuery.isSuccess && !knowledgePath);
  const openError = openFolderMutation.isError
    ? errorMessage(openFolderMutation.error) ?? t("settings.general.pageStorageOpenError")
    : null;
  const locationError = locationUnavailable
    ? t("settings.general.pageStorageUnavailable")
    : null;

  return (
    <SettingsGroup heading={t("settings.general.localData")} className="mem-fade-up" style={{ animationDelay: "0ms" }}>
      <SettingRow
        title={t("settings.general.pageStorageTitle")}
        description={t("settings.general.pageStorageDescription")}
        details={t("settings.general.pageStorageHelp")}
        warning={dailyBackupLine}
        error={locationError ?? openError}
        control={(
          <div className="settings-page-local-data-control">
            {knowledgePath ? (
              <>
                <span className="settings-page-local-data-path">{knowledgePath}</span>
                {web ? (
                  // A browser cannot open a folder on this computer; the path
                  // is what it can hand over.
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => void clipboardWrite(knowledgePath).then(() => setCopied(true), () => setCopied(false))}
                  >
                    {copied ? t("settings.general.copiedPath") : t("settings.general.copyPath")}
                  </Button>
                ) : (
                  <Button
                    variant="secondary"
                    size="sm"
                    loading={openFolderMutation.isPending}
                    aria-busy={openFolderMutation.isPending}
                    onClick={() => openFolderMutation.mutate(knowledgePath)}
                  >
                    {t("settings.general.openFolder")}
                  </Button>
                )}
              </>
            ) : knowledgePathQuery.isPending ? (
              <span role="status" aria-label={t("settings.general.pageStorageLoading")}>
                {t("settings.general.pageStorageLoading")}
              </span>
            ) : null}
          </div>
        )}
      />
    </SettingsGroup>
  );
}

/**
 * Export every page, across all Spaces, as an OKF v0.2 bundle.
 *
 * The daemon owns the bundle and the rules for which folders are safe to
 * write, so this block only picks a folder and reports what came back. A
 * refused folder (not empty and not an earlier Wenlan OKF export) arrives as a
 * 409 whose `error` sentence is the useful part; the HTTP prefix is not.
 */
function ExportSettingsBlock() {
  const { t } = useTranslation();
  const exportMutation = useMutation({
    mutationFn: async (targetDir: string) => ({
      targetDir,
      stats: await exportPagesAsOkf(targetDir),
    }),
  });

  const handleChooseFolder = async () => {
    const selected = await pickFolder({ title: t("settings.general.exportOkfDialogTitle") });
    // `null` is a cancelled picker: nothing to export, and no reason to clear
    // the last result the row is showing.
    if (selected === null) return;
    exportMutation.mutate(selected);
  };

  const result = exportMutation.isSuccess ? exportMutation.data : undefined;
  const exportReason = !exportMutation.isError
    ? null
    : isOkfExportDaemonTooOld(exportMutation.error)
      ? t("settings.general.exportOkfDaemonTooOld")
      : daemonErrorMessage(exportMutation.error) ?? errorMessage(exportMutation.error);
  const exportError = exportMutation.isError
    ? exportReason
      ? t("settings.general.exportOkfError", { reason: exportReason })
      : t("settings.general.exportOkfErrorUnknown")
    : null;
  const statusLines = exportMutation.isPending
    ? [t("settings.general.exportOkfRunning")]
    : result
      ? [
          t("settings.general.exportOkfDone", {
            count: result.stats.exported,
            path: result.targetDir,
          }),
          result.stats.skipped > 0
            ? t("settings.general.exportOkfSkipped", { count: result.stats.skipped })
            : null,
        ].filter((line): line is string => line !== null)
      : [];

  return (
    <SettingsGroup heading={t("settings.general.exportSection")} className="mem-fade-up" style={{ animationDelay: "0ms" }}>
        <SettingRow
          title={t("settings.general.exportOkfTitle")}
          description=""
          details={t("settings.general.exportOkfDescription")}
          control={
            <Button
              variant="secondary"
              size="sm"
              className="whitespace-nowrap"
              loading={exportMutation.isPending}
              aria-busy={exportMutation.isPending}
              onClick={handleChooseFolder}
            >
              {t("settings.general.exportOkfChoose")}
            </Button>
          }
          statusLine={
            // Always mounted so a screen reader hears the result arrive, not
            // only the next time the row re-renders.
            <div role="status" aria-live="polite">
              {statusLines.map((line) => (
                <p
                  key={line}
                  style={{
                    fontFamily: "var(--mem-font-body)",
                    fontSize: "var(--mem-text-description)",
                    color: "var(--mem-text-secondary)",
                    lineHeight: "1.5",
                    overflowWrap: "anywhere",
                  }}
                >
                  {line}
                </p>
              ))}
            </div>
          }
          warning={
            result && result.stats.failed > 0
              ? t("settings.general.exportOkfFailed", { count: result.stats.failed })
              : null
          }
          error={exportError}
        />
    </SettingsGroup>
  );
}

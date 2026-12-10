// SPDX-License-Identifier: AGPL-3.0-only
import { useId, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { setWeeklyRulesEnabled, weeklyRulesEnabled } from "../../../lib/tauri";
import { Card, Toggle } from "../settings/primitives";

export const WEEKLY_RULES_QUERY_KEY = ["weekly-rules-enabled"] as const;

/** The one switch for "Learn from the week" (UX-SKILL-54): once a week, at
 *  night, Wenlan turns what the person told their tools more than once into
 *  rules and tells them after, with Undo. Off until they turn it on. */
export function WeeklyRulesSetting() {
  const { t } = useTranslation();
  const titleId = useId();
  const detailId = useId();
  const queryClient = useQueryClient();
  const enabled = useQuery({
    queryKey: WEEKLY_RULES_QUERY_KEY,
    queryFn: weeklyRulesEnabled,
    retry: false,
  });
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const value = enabled.isSuccess ? enabled.data : undefined;

  const toggle = async () => {
    if (value === undefined || saving) return;
    setSaving(true);
    setFailed(false);
    try {
      await setWeeklyRulesEnabled(!value);
      queryClient.setQueryData(WEEKLY_RULES_QUERY_KEY, !value);
    } catch {
      setFailed(true);
    } finally {
      setSaving(false);
    }
  };

  return (
    <section className="mem-fade-up" data-testid="weekly-rules-setting">
      <Card padding="none">
        <div className="settings-row flex items-center justify-between gap-4 px-5 py-4">
          <div className="min-w-0">
            <div
              id={titleId}
              style={{ fontFamily: "var(--mem-font-body)", fontSize: "var(--mem-text-md)", fontWeight: 500, color: "var(--mem-text)" }}
            >
              {t("weeklyRules.setting.title")}
            </div>
            <p id={detailId} className="mt-0.5 text-[length:var(--mem-text-xs)] text-[var(--mem-text-tertiary)]">
              {t("weeklyRules.setting.detail")}
            </p>
          </div>
          <Toggle
            enabled={value === true}
            valueUnknown={value === undefined || saving}
            unknownState={saving ? "saving" : enabled.isPending ? "loading" : "unavailable"}
            onToggle={() => void toggle()}
            aria-label={t("weeklyRules.setting.title")}
            aria-describedby={detailId}
          />
        </div>
        {failed ? (
          <p className="px-5 pb-4 text-[length:var(--mem-text-sm)] text-[var(--mem-status-danger-text)]" role="alert">
            {t("weeklyRules.setting.failed")}
          </p>
        ) : null}
      </Card>
    </section>
  );
}

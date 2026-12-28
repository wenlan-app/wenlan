// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getRulesSetupReview, type OwnPermissionsLine } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { BUSY_RETRY, RULES_REVIEW_QUERY_KEY } from "../skills/useRulesSetup";
import "./activityDiscoveries.css";

function Line({ line }: { line: OwnPermissionsLine }) {
  const { t, i18n } = useTranslation();
  const [open, setOpen] = useState(false);
  const count = line.changes.length;
  const onlyRemoved = line.changes.every(({ after }) => after === undefined);
  // What a tool may do now comes before what it may no longer do.
  const ordered = [...line.changes.filter(({ after }) => after !== undefined), ...line.changes.filter(({ after }) => after === undefined)];
  const words = ({ before, after }: OwnPermissionsLine["changes"][number]) =>
    after === undefined ? onlyRemoved ? before : t("activityPermissions.removedOne", { permission: before })
      : before === undefined ? t("activityPermissions.addedOne", { permission: after })
        : t("activityPermissions.changedOne", { before, after });
  return (
    <li className="mem-activity-discovery-row" data-testid="activity-own-permissions-row">
      <div className="mem-activity-discovery-row-copy">
        <h4>{t(onlyRemoved ? "activityPermissions.removed" : "activityPermissions.changed", { tool: line.tool, count })} · {relativeTime(line.at, t, i18n.language)}</h4>
        {open && <ul>{ordered.map((change, index) => <li key={index}>{words(change)}</li>)}</ul>}
      </div>
      <button type="button" className="mem-activity-discovery-action" aria-expanded={open} onClick={() => setOpen(!open)}>
        {t(open ? "activityPermissions.hide" : "activityPermissions.show", { count })}
      </button>
    </li>
  );
}

/** Permissions an AI tool changed in its own file (UX-SKILL-17). Wenlan neither
 *  copies nor puts them back, so they are told here and never asked. */
export default function ActivityOwnPermissions() {
  const { t } = useTranslation();
  const review = useQuery({ queryKey: RULES_REVIEW_QUERY_KEY, queryFn: getRulesSetupReview, staleTime: 30_000, ...BUSY_RETRY });
  const lines = review.data?.own_permissions ?? [];
  if (!lines.length) return null;
  return (
    <section className="mem-activity-discoveries" aria-label={t("activityPermissions.title")} data-testid="activity-own-permissions">
      <div className="mem-activity-discoveries-body">
        <ul>{lines.map((line, index) => <Line key={`${line.tool}-${line.at}-${index}`} line={line} />)}</ul>
      </div>
    </section>
  );
}

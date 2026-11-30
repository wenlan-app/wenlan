// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { teamLibrarySent, type TeamSentPlace } from "../../../lib/tauri";
import { relativeMs } from "./format";

export const TEAM_SENT_QUERY_KEY = ["team-library-sent"] as const;

function placeName(place: TeamSentPlace, team: string, t: TFunction): string {
  return place.space ? t("team.sentPlaceSpace", { team, space: place.space.name }) : team;
}

/** A quiet line naming where this page was sent on the team this computer runs (UX-SHARE-8). */
export function TeamSentLine({ pageId }: { readonly pageId: string }) {
  const { t, i18n } = useTranslation();
  const query = useQuery({
    queryKey: [...TEAM_SENT_QUERY_KEY, "page", pageId],
    queryFn: () => teamLibrarySent("page", pageId),
    retry: false,
  });
  const places = query.data?.places ?? [];
  if (places.length === 0) return null;
  const locale = i18n.language?.startsWith("zh") ? i18n.language : undefined;
  return (
    <div className="note-info-team-sent">
      {places.map((place) => {
        const team = place.team.name?.trim() || t("team.unnamed");
        const at = place.published_at ? Date.parse(place.published_at) : NaN;
        const when = Number.isFinite(at) ? relativeMs(at, locale) : null;
        return (
          <p key={place.item_id}>
            {when
              ? t("team.sentTo", { place: placeName(place, team, t), when })
              : t("team.sentToUndated", { place: placeName(place, team, t) })}
          </p>
        );
      })}
    </div>
  );
}

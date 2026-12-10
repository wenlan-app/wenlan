// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { Brain, LinkSimple, Shapes } from "@phosphor-icons/react";
import { PageIcon } from "../assets/PageIcon";
import { Button } from "../settings/primitives";
import { daemonErrorMessage, distillReview, listRefinements, rejectRefinement } from "../../../lib/tauri";
import { ACTIVITY_QUERY_KEY } from "../../../lib/useActivity";
import { DISTILL_REVIEW_SESSION_QUERY_KEY, pageCandidateItems } from "../pages/pageReviewSignals";
import { REVIEW_DECISION_ACTIONS } from "../reviewDisposition";
import { reviewKindLabel, useReviewItemSummary } from "../ReviewDialog";
import { type ReviewItem } from "../useReviewQueue";
import { reviewSuppressKey, useSuppressedReviewItems } from "../reviewSuppression";
import "./activityDiscoveries.css";

/** The daemon's own cap on one queue listing (it applies when no limit is
 * sent); only used to say the list may be cut short. */
const DAEMON_QUEUE_CAP = 500;

type FoundKind = "duplicates" | "terms" | "repair" | "related";
const FOUND_KINDS: FoundKind[] = ["duplicates", "terms", "repair", "related"];

/** Which plain-word group a found row belongs to. */
function foundKind(action: string): FoundKind {
  if (action === "entity_merge" || action === "dedup_merge") return "duplicates";
  if (action === "vocab_promote") return "terms";
  if (action === "lint_repair_review") return "repair";
  return "related";
}

const UUID_LABEL = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/iu;

const PATH_LIKE = /^(?:[\\/]|~[\\/]|[A-Za-z]:[\\/])/u;

/// A topic label the engine took from a file path or an id reads as the file's
/// short name, or "Topic without a name" when nothing readable is left.
export function topicName(label: string, t: TFunction): string {
  // Only a label that starts like a path is one: "CI/CD" is a topic. A source
  // chunk id ("vault::/Users/me/notes/a.md::1") carries its path in the middle.
  const trimmed = label.trim();
  const path = PATH_LIKE.test(trimmed) ? trimmed : trimmed.split("::").map(part => part.trim()).find(part => PATH_LIKE.test(part));
  const name = path ? path.split(/[\\/]/u).filter(Boolean).pop() ?? "" : trimmed;
  return name && !UUID_LABEL.test(name) ? name : t("activityDiscoveries.untitledTopic");
}

function Finding({ item, query, onDismiss, dismissPending }: {
  item: ReviewItem & { kind: "refinement" };
  /** Lower-cased search text; a row whose title does not contain it is not drawn. */
  query: string;
  onDismiss: (item: ReviewItem & { kind: "refinement" }) => void;
  dismissPending: boolean;
}) {
  const { t } = useTranslation();
  const summary = useReviewItemSummary(item);
  const crossSpace = item.action === "cross_space_discovery";
  const crossSpacePayload = item.payload?.action === "cross_space_discovery" ? item.payload : null;
  // Until the two names load (or when one is gone) the summary falls back to a
  // kind label such as "Entity merge"; say what was found in plain words instead.
  const title = crossSpace
    ? t("activityDiscoveries.crossSpace")
    : summary.title === reviewKindLabel(t, item)
      ? t(`activityDiscoveries.row.${foundKind(item.action)}`)
      : summary.title;
  if (query && !title.toLowerCase().includes(query)) return null;
  return <li className="mem-activity-discovery-row">
    <div className="mem-activity-discovery-row-copy">
      <h4>{title}</h4>
      {crossSpacePayload && <>
        <p className="mem-activity-cross-space-count">{t("activityDiscoveries.crossSpaceMemoryCount", { count: crossSpacePayload.memory_count })}</p>
        <div className="mem-activity-space-tokens" aria-label={crossSpacePayload.spaces.join(", ")}>
          {crossSpacePayload.spaces.map((space, index) => <span className="mem-activity-space-token-group" key={`${space}-${index}`}>
            {index > 0 && <LinkSimple className="mem-activity-space-link" size={14} aria-hidden="true" />}
            <span className="mem-activity-space-token">{space}</span>
          </span>)}
        </div>
      </>}
    </div>
    <button className="mem-activity-discovery-action" type="button" disabled={dismissPending} onClick={() => onDismiss(item)}>{t("review.dismiss")}</button>
  </li>;
}

/** Read-only suggestions are shown on Activity, outside the decision queue. */
export default function ActivityDiscoveries() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { hiddenKeys, hiddenEntries, hide, restore } = useSuppressedReviewItems();
  const [kindFilter, setKindFilter] = useState<FoundKind | "all">("all");
  const [search, setSearch] = useState("");
  const discoveries = useQuery({
    queryKey: DISTILL_REVIEW_SESSION_QUERY_KEY,
    queryFn: distillReview,
    staleTime: 30_000,
    gcTime: Infinity,
    retry: false,
  });
  const refinements = useQuery({
    // Its own key: Review's list leaves what Wenlan found out.
    queryKey: ["refinement-proposals", "with-found"],
    queryFn: () => listRefinements(undefined, true),
    staleTime: 30_000,
    retry: false,
  });
  // What Review lists (the daemon's one filter). Whatever it lists, such as a
  // Source repair a person must finish, is decided there, not found here.
  const queue = useQuery({
    queryKey: ["refinement-proposals", "queue"],
    queryFn: () => listRefinements(),
    staleTime: 30_000,
    retry: false,
  });
  const dismiss = useMutation({
    mutationFn: (item: ReviewItem & { kind: "refinement" }) => rejectRefinement(item.id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["refinement-proposals"] });
      void queryClient.invalidateQueries({ queryKey: ACTIVITY_QUERY_KEY });
    },
  });
  const inQueue = new Set((queue.data?.proposals ?? []).map(proposal => proposal.id));
  const found = (refinements.data?.proposals ?? []).map((proposal): ReviewItem & { kind: "refinement" } => ({
    kind: "refinement", id: proposal.id, action: proposal.action,
    sourceIds: proposal.source_ids, payload: proposal.payload ?? null,
    confidence: proposal.confidence, timestampMs: null,
  })).filter(item => !item.id.startsWith("example:") && !REVIEW_DECISION_ACTIONS.includes(item.action) && !inQueue.has(item.id));
  const foundCounts = Object.fromEntries(FOUND_KINDS.map(kind => [kind, found.filter(item => foundKind(item.action) === kind).length])) as Record<FoundKind, number>;
  const foundShown = found.filter(item => kindFilter === "all" || foundKind(item.action) === kindFilter);
  const query = search.trim().toLowerCase();
  const dismissMessage = dismiss.error
    ? daemonErrorMessage(dismiss.error) === "repair_write_fence_conflict"
      ? t("sourceRepair.sourceBusy")
      : t("activityDiscoveries.dismissFailed")
    : null;
  const candidates = pageCandidateItems(discoveries.data, t("review.untitledCluster"))
    .filter((item): item is Extract<ReviewItem, { kind: "page_candidate" }> =>
      item.kind === "page_candidate" && !hiddenKeys.has(reviewSuppressKey(item) ?? ""));
  const topics = (discoveries.data?.orphan_topics ?? []).map((topic): ReviewItem & { kind: "topic" } => ({
    kind: "topic", id: topic.label, label: topic.label, count: topic.count, timestampMs: null,
  })).filter((item): item is Extract<ReviewItem, { kind: "topic" }> =>
    !hiddenKeys.has(reviewSuppressKey(item) ?? ""));
  const pending = discoveries.isPending || refinements.isPending || queue.isPending;
  const failed = discoveries.isError || refinements.isError || queue.isError;
  const partial = (refinements.data?.proposals.length ?? 0) >= DAEMON_QUEUE_CAP;
  const activityHiddenEntries = hiddenEntries.filter((entry) => entry.kind === "page_candidate" || entry.kind === "topic");
  const hasResults = candidates.length + topics.length + found.length > 0;
  const firstSourceExcerpt = (contents: string[]) => contents.find((content) => content.trim().length > 0)?.trim();
  const groupHeading = (Icon: typeof Brain | typeof PageIcon, label: string, count: number) => <h3>
    <Icon size={18} weight="regular" aria-hidden="true" />
    <span>{label}</span>
    <span className="mem-activity-discovery-group-count" aria-label={`${count}`}>{count}</span>
  </h3>;
  return <section className="mem-activity-discoveries" aria-labelledby="mem-activity-suggestions-title">
    <h2 id="mem-activity-suggestions-title" className="mem-activity-section-title">{t("activityDiscoveries.title")}</h2>
    <div className="mem-activity-discoveries-body">
      <p className="mem-activity-discovery-hint">{t("activityDiscoveries.hint")}</p>
      {pending && <p role="status">{t("activityDiscoveries.loading")}</p>}
      {failed && <div role="alert"><p>{t("activityDiscoveries.failed")}</p><Button type="button" variant="secondary" size="sm" onClick={() => { void discoveries.refetch(); void refinements.refetch(); void queue.refetch(); }}>{t("activityDiscoveries.retry")}</Button></div>}
      {dismissMessage && <p role="alert">{dismissMessage}</p>}
      {partial && <p>{t("activityDiscoveries.partial")}</p>}
      {!pending && !failed && !partial && !hasResults && <p>{t("activityDiscoveries.empty")}</p>}
      {candidates.length > 0 && <section className="mem-activity-discovery-group">
        {groupHeading(PageIcon, t("activityDiscoveries.candidates"), candidates.length)}
        <ul>{candidates.map((item) => <li className="mem-activity-discovery-row" key={item.id}>
          <div className="mem-activity-discovery-row-copy">
            <h4>{item.title}</h4>
            <p className="mem-activity-discovery-hint">{t("activityDiscoveries.notGenerated")} · {t("activityDiscoveries.sourceCount", { count: item.cluster.source_ids.length })}</p>
            {firstSourceExcerpt(item.cluster.contents) && <p className="mem-activity-discovery-excerpt">{firstSourceExcerpt(item.cluster.contents)}</p>}
            {item.cluster.contents.length > 0 && <details className="mem-activity-source-preview"><summary>{t("knowledgeContext.sources")}</summary><ul>{item.cluster.contents.map((content, i) => <li key={i} className="mem-activity-discovery-source">{content}</li>)}</ul></details>}
          </div>
          <button className="mem-activity-discovery-action" type="button" onClick={() => hide(item)}>{t("review.hide")}</button>
        </li>)}</ul>
      </section>}
      {found.length > 0 && <details className="mem-activity-discovery-group mem-activity-found">
        <summary>{groupHeading(Brain, t("activityDiscoveries.found"), found.length)}</summary>
        <p className="mem-activity-discovery-hint">{t("activityDiscoveries.foundHint")}</p>
        <div className="mem-activity-found-tools">
          <div className="mem-activity-found-chips" role="group" aria-label={t("activityDiscoveries.found")}>
            {(["all", ...FOUND_KINDS.filter(kind => foundCounts[kind] > 0)] as const).map(kind => <button
              key={kind} type="button" className="mem-activity-found-chip" aria-pressed={kindFilter === kind}
              onClick={() => setKindFilter(kind)}>
              {kind === "all" ? t("review.filterAll") : t(`activityDiscoveries.kind.${kind}`)}
              <span className="mem-activity-found-chip-count">{kind === "all" ? found.length : foundCounts[kind]}</span>
            </button>)}
          </div>
          <input className="mem-activity-found-search" type="search" value={search}
            aria-label={t("activityDiscoveries.foundSearch")} placeholder={t("activityDiscoveries.foundSearch")}
            onChange={event => setSearch(event.target.value)} />
        </div>
        <ul>{foundShown.map(item => <Finding key={item.id} item={item} query={query} onDismiss={dismiss.mutate} dismissPending={dismiss.isPending} />)}</ul>
        <p className="mem-activity-discovery-hint mem-activity-found-none">{t("activityDiscoveries.foundNone")}</p>
      </details>}
      {topics.length > 0 && <section className="mem-activity-discovery-group">{groupHeading(Shapes, t("activityDiscoveries.topics"), topics.length)}<ul>{topics.map(topic => <li className="mem-activity-discovery-row" key={topic.label}>
        <div className="mem-activity-discovery-row-copy"><h4>{topicName(topic.label, t)}</h4><p className="mem-activity-discovery-hint">{t("activityDiscoveries.topicCount", { count: topic.count })}</p></div>
        <button className="mem-activity-discovery-action" type="button" onClick={() => hide(topic)}>{t("review.hide")}</button>
      </li>)}</ul></section>}
      {activityHiddenEntries.length > 0 && <details className="mem-activity-hidden-results">
        <summary>{t("review.hiddenSectionTitle")}</summary>
        <ul>{activityHiddenEntries.map((entry) => <li key={entry.key}>
          <span>{topicName(entry.label, t)}</span> <button className="mem-activity-discovery-action" type="button" onClick={() => restore(entry.key)}>{t("review.restore")}</button>
        </li>)}</ul>
      </details>}
    </div>
  </section>;
}

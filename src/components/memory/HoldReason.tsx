// SPDX-License-Identifier: AGPL-3.0-only
import { useTranslation } from "react-i18next";
import { holdReasonWords } from "../../lib/heldResults";

/** Stands for the reason in the translated sentence, so it can be split there. */
const REASON = "\u0000";

/**
 * Why a memory is on hold, in its sentence ("On hold: … Your AI tools are not
 * given it until you decide …"), a tool's disagreement said in the person's
 * language around the tool's own words. Code a tool's note marked with backticks
 * reads as inline code, as in the memory's own text, never as raw backticks.
 */
export function HoldReason({ reason }: { readonly reason: string }) {
  const { t } = useTranslation();
  const [before, after = ""] = t("memoryDetail.onHold", { reason: REASON }).split(REASON);
  const words = holdReasonWords(t, reason);
  return <>{before}{words.split(/(`[^`\n]+`)/u).map((part, index) => index % 2
    ? <code key={index} className="memory-detail-inline-code">{part.slice(1, -1)}</code>
    : part)}{after}</>;
}

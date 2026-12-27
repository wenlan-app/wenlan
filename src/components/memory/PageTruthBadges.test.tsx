// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { PageTruthBadges } from "./PageTruthBadges";
import type { PageCitation, PageTruth } from "../../lib/tauri";

const supportedAndReviewed: PageTruth = { supported: true, human_reviewed: true };
const provisionalAndUnreviewed: PageTruth = { supported: false, human_reviewed: false };

describe("PageTruthBadges", () => {
  it("renders both axes once the cutover is live and the page carries truth data", () => {
    render(<PageTruthBadges cutoverLive truth={supportedAndReviewed} />);

    expect(screen.getByTestId("page-truth-support")).toHaveTextContent("Supported");
    expect(screen.getByTestId("page-truth-review")).toHaveTextContent("Reviewed");
  });

  it("renders nothing before the cutover goes live, even with truth data present", () => {
    // The safety property: a page must never show a vault-wide "Provisional"
    // badge ahead of the daemon's own cutover ceremony, however complete the
    // truth data on the wire looks.
    const { container } = render(<PageTruthBadges cutoverLive={false} truth={supportedAndReviewed} />);

    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByTestId("page-truth-support")).not.toBeInTheDocument();
    expect(screen.queryByTestId("page-truth-review")).not.toBeInTheDocument();
  });

  it("renders nothing when the page carries no truth data", () => {
    const { container } = render(<PageTruthBadges cutoverLive truth={null} />);

    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByTestId("page-truth-support")).not.toBeInTheDocument();
  });

  it("renders nothing when truth is undefined", () => {
    const { container } = render(<PageTruthBadges cutoverLive />);

    expect(container).toBeEmptyDOMElement();
  });

  it("says a page from an older daemon without a verdict is not checked, not failed", () => {
    render(<PageTruthBadges cutoverLive truth={provisionalAndUnreviewed} />);

    const support = screen.getByTestId("page-truth-support");
    const review = screen.getByTestId("page-truth-review");
    expect(support).toHaveTextContent("Not checked");
    expect(support.className).toContain("wiki-page-state--truth-unevaluated");
    expect(review).toHaveTextContent("Unreviewed");
    expect(review.className).toContain("wiki-page-state--truth-unreviewed");
  });

  it("tells a failed check apart from one that never ran", () => {
    const { rerender } = render(<PageTruthBadges cutoverLive truth={{ supported: false, support: "unsupported", human_reviewed: false }} />);
    expect(screen.getByTestId("page-truth-support")).toHaveTextContent("Unsupported");
    expect(screen.getByTestId("page-truth-support").className).toContain("wiki-page-state--truth-unsupported");

    rerender(<PageTruthBadges cutoverLive truth={{ supported: false, support: "unevaluated", human_reviewed: false }} />);
    expect(screen.getByTestId("page-truth-support")).toHaveTextContent("Not checked");
  });

  it("reads a support word from a newer daemon as not checked", () => {
    render(<PageTruthBadges cutoverLive truth={{ supported: false, support: "unknown", human_reviewed: false }} />);
    expect(screen.getByTestId("page-truth-support")).toHaveTextContent("Not checked");
  });

  it("leaves out Not checked once every source was read (UX-WHO-11)", () => {
    const truth: PageTruth = { supported: false, support: "unevaluated", human_reviewed: false };
    const cite = (status: PageCitation["status"], checked_by?: string): PageCitation => ({
      occurrence: 1, marker: 1, source_kind: "memory", locator: "mem_tram", score: 0.5, status, scope: "sentence", checked_by,
    });
    const read = cite("verified", "cloud/source-quotes-v2");
    const { rerender } = render(<PageTruthBadges cutoverLive truth={truth} />);
    // Not read yet, a source since removed, words that only failed to match, and a source nobody
    // could settle.
    const removed = { ...cite("unevaluated"), historical: true };
    for (const unread of [cite("unevaluated"), removed, cite("unverified"), cite("unverified", "unread/source-quotes-v2")]) {
      rerender(<PageTruthBadges cutoverLive truth={truth} citations={[read, unread]} />);
      expect(screen.getByTestId("page-truth-support")).toHaveTextContent("Not checked");
    }

    rerender(<PageTruthBadges cutoverLive truth={truth} citations={[read, cite("unverified", "cloud/source-quotes-v2")]} />);
    expect(screen.queryByTestId("page-truth-support")).toBeNull();
    expect(screen.getByTestId("page-truth-review")).toBeInTheDocument();
  });
});

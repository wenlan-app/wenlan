// SPDX-License-Identifier: AGPL-3.0-only
// Fixture-only interaction sketch for the proposed Guidance flow.
import { useState } from "react";
import { createRoot } from "react-dom/client";
import "./guidance-demo.css";

type Choice = "team" | "personal" | "review" | null;

function GuidanceDemo() {
  const [choice, setChoice] = useState<Choice>(null);

  const reset = () => setChoice(null);

  return (
    <main className="demo-shell">
      <header className="topbar">
        <a className="brand" href="#top" aria-label="Wenlan demo home">
          <span className="brand-mark">w</span>
          <span>wenlan</span>
        </a>
        <span className="demo-label"><span className="pulse" /> INTERACTIVE CONCEPT</span>
        <button className="reset-button" type="button" onClick={reset}>Reset demo <span aria-hidden="true">↺</span></button>
      </header>

      <section className="intro" id="top">
        <div className="eyebrow"><span className="eyebrow-line" /> A calmer way to handle rule conflicts</div>
        <h1>Bring both kinds of guidance<br /><em>into the conversation.</em></h1>
        <p className="intro-copy">Project guidance and your personal preferences both inform the task. When they point different ways, the agent shows what came from where.</p>
      </section>

      <section className="workspace" aria-label="Guidance workflow demo">
        <div className="workflow-column">
          <div className="section-heading">
            <span className="step-number">01</span>
            <div><h2>New task from Jira</h2><p>WEB-284 · CSV export for activity reports</p></div>
          </div>

          <article className="ticket-card">
            <div className="ticket-topline"><span className="jira-icon">J</span><span>WEB-284</span><span className="ticket-dot">·</span><span>Assigned to you</span><span className="ticket-status">IN PROGRESS</span></div>
            <h3>Add CSV export to activity reports</h3>
            <p>Let workspace admins export the activity table as a CSV file. Keep the export consistent with the filters currently applied.</p>
            <div className="ticket-footer"><span className="avatar">JD</span><span>Jordan Davis</span><span className="ticket-dot">·</span><span>Updated 12 min ago</span></div>
          </article>

          <div className="section-heading decision-heading">
            <span className="step-number">02</span>
            <div><h2>The agent starts planning</h2><p>It finds relevant team and personal guidance</p></div>
          </div>

          <div className="guidance-sources" aria-label="Guidance relevant to this task">
            <article className="source-card team-source">
              <div className="source-heading"><span className="source-icon">✳</span><span className="source-label">TEAM GUIDANCE</span><span className="memory-scope">Activity platform</span></div>
              <p>“Use existing export utilities when they meet the task requirements.”</p>
              <div className="memory-source"><span className="source-dot" /> Shared with the project</div>
            </article>
            <article className="source-card personal-source">
              <div className="source-heading"><span className="source-icon personal-icon">◉</span><span className="source-label">YOUR GUIDANCE</span><span className="memory-scope">Jordan’s preferences</span></div>
              <p>“For CSV exports, prefer csv-stringify when it makes edge cases easier to handle.”</p>
              <div className="memory-source"><span className="personal-dot" /> Applies to your work</div>
            </article>
          </div>

          <div className="agent-note"><span className="agent-avatar">✦</span><div><span className="agent-name">CODING AGENT</span><p>The existing utility meets WEB-284’s requirements. csv-stringify is optional here, but matches your personal preference.</p></div></div>
        </div>

        <div className="flow-connector" aria-hidden="true"><span>↓</span></div>

        <div className="guidance-column">
          <div className="section-heading">
            <span className="step-number active">03</span>
            <div><h2>Guidance steps in</h2><p>A preference differs from the project guidance</p></div>
          </div>

          <article className={`guidance-card ${choice ? "resolved" : ""}`}>
            <div className="guidance-card-head">
              <div className="guidance-symbol">✳</div>
              <div><div className="guidance-kicker">A QUICK CHECK</div><div className="guidance-title">Your preference differs from team guidance</div></div>
              <span className="once-chip">ONCE PER TASK</span>
            </div>
            <div className="conflict-sources" aria-label="Guidance in tension">
              <div><span className="source-pill team-pill">TEAM</span><p>Use the existing export utility when it meets the requirements.</p></div>
              <div><span className="source-pill personal-pill">YOU</span><p>Prefer csv-stringify for CSV exports when it helps with edge cases.</p></div>
            </div>
            <div className="agent-reason"><span className="reason-label">AGENT’S REASON</span><p>The existing utility is sufficient for this ticket. Adding the package is optional, so these two preferences point to different choices.</p></div>

            {!choice ? (
              <div className="choice-list" aria-label="Choose how to proceed">
                <button className="choice primary-choice" type="button" onClick={() => setChoice("team")}>
                  <span className="choice-icon">↗</span><span><strong>Follow team guidance</strong><small>Use the existing export utilities</small></span><span className="choice-arrow">→</span>
                </button>
                <button className="choice" type="button" onClick={() => setChoice("personal")}>
                  <span className="choice-icon personal-choice-icon">◉</span><span><strong>Use your preference for WEB-284</strong><small>Use csv-stringify for this task only</small></span><span className="choice-arrow">→</span>
                </button>
                <button className="choice" type="button" onClick={() => setChoice("review")}>
                  <span className="choice-icon muted-icon">✎</span><span><strong>Review your personal guidance</strong><small>Change your preference for future tasks</small></span><span className="choice-arrow">→</span>
                </button>
              </div>
            ) : (
              <div className={`outcome outcome-${choice}`} role="status" aria-live="polite">
                <span className="outcome-check">{choice === "review" ? "✎" : "✓"}</span>
                <div>
                  <strong>{choice === "team" ? "Demo: follow team guidance" : choice === "personal" ? "Demo: use your preference" : "Demo: review your personal guidance"}</strong>
                  <p>{choice === "team" ? "The preview uses existing export utilities for WEB-284. Your personal preference stays available for other tasks." : choice === "personal" ? "The preview uses csv-stringify for WEB-284 only. No exception is saved; neither guidance source changes." : "The preview would open your personal guidance to review. Nothing is saved or sent to the team in this demo."}</p>
                </div>
              </div>
            )}

            <div className="card-footnote"><span>◌</span> Personal preferences do not override locked team rules.</div>
          </article>

          <div className="noise-note"><span className="noise-icon">⌁</span><p><strong>Designed to stay quiet.</strong> The agent checks relevant team and personal guidance while planning, then raises a prompt only for a consequential conflict—and only once for this task.</p></div>
        </div>
      </section>

      <footer className="demo-footer"><span>CONCEPT DEMO · FIXTURE ONLY</span><span>Nothing here changes Wenlan’s production behavior.</span><a href="https://github.com/wenlan-app/wenlan/blob/main/docs/ux/spec.md">Explore Wenlan <span aria-hidden="true">↗</span></a></footer>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(<GuidanceDemo />);

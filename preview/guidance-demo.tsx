// SPDX-License-Identifier: AGPL-3.0-only
// Fixture-only interaction sketch for the proposed Guidance flow.
import { useState } from "react";
import { createRoot } from "react-dom/client";
import "./guidance-demo.css";

type Choice = "follow" | "allow" | "review" | null;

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
        <h1>Keep team knowledge<br /><em>in the conversation.</em></h1>
        <p className="intro-copy">Guidance gives an agent useful project context, then makes room for a good reason to do something different.</p>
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
            <div><h2>The agent starts planning</h2><p>It finds one relevant piece of team knowledge</p></div>
          </div>

          <article className="memory-card">
            <div className="memory-icon">✳</div>
            <div className="memory-content">
              <div className="memory-meta"><span>PROJECT GUIDANCE</span><span className="memory-scope">Activity platform</span></div>
              <p>“Prefer existing export utilities. Add a dependency only when the current stack can’t meet the requirement.”</p>
              <div className="memory-source"><span className="source-dot" /> Team knowledge <span className="ticket-dot">·</span> Updated 3 weeks ago</div>
            </div>
          </article>

          <div className="agent-note"><span className="agent-avatar">✦</span><div><span className="agent-name">CODING AGENT</span><p>I found a small CSV package that would simplify quoting and escaping. I’m considering adding it.</p></div></div>
        </div>

        <div className="flow-connector" aria-hidden="true"><span>↓</span></div>

        <div className="guidance-column">
          <div className="section-heading">
            <span className="step-number active">03</span>
            <div><h2>Guidance steps in</h2><p>A meaningful conflict, with a clear choice</p></div>
          </div>

          <article className={`guidance-card ${choice ? "resolved" : ""}`}>
            <div className="guidance-card-head">
              <div className="guidance-symbol">✳</div>
              <div><div className="guidance-kicker">A QUICK CHECK</div><div className="guidance-title">This may conflict with project guidance</div></div>
              <span className="once-chip">ONCE PER TASK</span>
            </div>
            <div className="conflict-copy"><span className="quote-mark">“</span><p>The project guidance says to add a dependency only if the existing stack can’t meet the requirement.</p></div>
            <div className="agent-reason"><span className="reason-label">AGENT’S REASON</span><p>A CSV package would handle edge cases consistently. I can also use the existing utilities if you prefer.</p></div>

            {!choice ? (
              <div className="choice-list" aria-label="Choose how to proceed">
                <button className="choice primary-choice" type="button" onClick={() => setChoice("follow")}>
                  <span className="choice-icon">↗</span><span><strong>Follow the guidance</strong><small>Use the existing export utilities</small></span><span className="choice-arrow">→</span>
                </button>
                <button className="choice" type="button" onClick={() => setChoice("allow")}>
                  <span className="choice-icon muted-icon">✓</span><span><strong>Allow this for WEB-284</strong><small>Continue with the package; keep guidance as-is</small></span><span className="choice-arrow">→</span>
                </button>
                <button className="choice" type="button" onClick={() => setChoice("review")}>
                  <span className="choice-icon muted-icon">✎</span><span><strong>Review this guidance</strong><small>Draft a change for the team to consider</small></span><span className="choice-arrow">→</span>
                </button>
              </div>
            ) : (
              <div className={`outcome outcome-${choice}`} role="status" aria-live="polite">
                <span className="outcome-check">{choice === "review" ? "✎" : "✓"}</span>
                <div>
                  <strong>{choice === "follow" ? "Demo: follow the guidance" : choice === "allow" ? "Demo: one-task exception" : "Demo: guidance change draft"}</strong>
                  <p>{choice === "follow" ? "The preview shows the agent using existing export utilities for this task." : choice === "allow" ? "The preview shows the package allowed for WEB-284. No exception is saved; shared guidance stays unchanged." : "The preview shows a possible draft. Nothing is saved or sent to the team, and the current guidance stays active."}</p>
                </div>
              </div>
            )}

            <div className="card-footnote"><span>◌</span> Advice, not a block. You stay in control.</div>
          </article>

          <div className="noise-note"><span className="noise-icon">⌁</span><p><strong>Designed to stay quiet.</strong> The agent checks relevant guidance while planning, then raises a prompt only for a consequential conflict—and only once for this task.</p></div>
        </div>
      </section>

      <footer className="demo-footer"><span>CONCEPT DEMO · FIXTURE ONLY</span><span>Nothing here changes Wenlan’s production behavior.</span><a href="https://github.com/wenlan-app/wenlan/blob/main/docs/ux/spec.md">Explore Wenlan <span aria-hidden="true">↗</span></a></footer>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(<GuidanceDemo />);

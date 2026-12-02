// SPDX-License-Identifier: AGPL-3.0-only
import { useLayoutEffect, useRef, useState } from "react";

/** One line of copy that never wraps while a shorter wording is left: it
 *  shows the first of `texts` that fits on one line, and the last one wraps
 *  if it must, so nothing is cut off. The full wording is its title once a
 *  shorter one shows. A wider row brings the longer wording back. It measures
 *  again whenever its width changes, even when the longest wording already
 *  shows, and when a font finishes loading, so a line measured before the row
 *  settled is never left cut. */
export function FitText({ texts, className, id, as: Tag = "p", role }: {
  readonly texts: readonly string[];
  readonly className?: string;
  readonly id?: string;
  readonly as?: "p" | "span" | "li";
  readonly role?: string;
}) {
  const ref = useRef<HTMLElement | null>(null);
  const key = texts.join("\u0000");
  // `pass` counts measures, so asking again from the first wording re-runs the
  // check even when the first wording is already the one on screen.
  const [fit, setFit] = useState({ key, at: 0, pass: 0 });
  const at = fit.key === key ? Math.min(fit.at, texts.length - 1) : 0;
  const last = at >= texts.length - 1;
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element || last) return;
    if (element.scrollWidth > element.clientWidth + 1) setFit((current) => ({ key, at: at + 1, pass: current.pass }));
  }, [key, at, last, fit.pass]);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element || texts.length < 2) return;
    const again = () => setFit((current) => ({ key, at: 0, pass: current.pass + 1 }));
    let width = element.clientWidth;
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(() => {
      if (element.clientWidth === width) return;
      width = element.clientWidth;
      again();
    });
    observer?.observe(element);
    const fonts = typeof document === "undefined" ? undefined : document.fonts;
    fonts?.addEventListener?.("loadingdone", again);
    return () => {
      observer?.disconnect();
      fonts?.removeEventListener?.("loadingdone", again);
    };
  }, [key, texts.length]);
  return <Tag ref={(element: HTMLElement | null) => { ref.current = element; }} id={id} role={role}
    className={`rules-fit${className ? ` ${className}` : ""}`} data-fit={last ? "last" : undefined}
    title={at > 0 ? texts[0] : undefined}>{texts[at]}</Tag>;
}

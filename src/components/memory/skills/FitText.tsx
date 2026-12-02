// SPDX-License-Identifier: AGPL-3.0-only
import { useLayoutEffect, useRef, useState } from "react";

/** One line of copy that never wraps while a shorter wording is left: it
 *  shows the first of `texts` that fits on one line, and the last one wraps
 *  if it must, so nothing is cut off. The full wording is its title once a
 *  shorter one shows. A wider row brings the longer wording back. */
export function FitText({ texts, className, id, as: Tag = "p", role }: {
  readonly texts: readonly string[];
  readonly className?: string;
  readonly id?: string;
  readonly as?: "p" | "span" | "li";
  readonly role?: string;
}) {
  const ref = useRef<HTMLElement | null>(null);
  const key = texts.join("\u0000");
  const [fit, setFit] = useState({ key, at: 0 });
  const at = fit.key === key ? Math.min(fit.at, texts.length - 1) : 0;
  const last = at >= texts.length - 1;
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element || last) return;
    if (element.scrollWidth > element.clientWidth + 1) setFit({ key, at: at + 1 });
  }, [key, at, last]);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element || typeof ResizeObserver === "undefined" || texts.length < 2) return;
    let width = element.clientWidth;
    const observer = new ResizeObserver(() => {
      if (element.clientWidth === width) return;
      width = element.clientWidth;
      setFit({ key, at: 0 });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [key, texts.length]);
  return <Tag ref={(element: HTMLElement | null) => { ref.current = element; }} id={id} role={role}
    className={`rules-fit${className ? ` ${className}` : ""}`} data-fit={last ? "last" : undefined}
    title={at > 0 ? texts[0] : undefined}>{texts[at]}</Tag>;
}

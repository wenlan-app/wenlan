// SPDX-License-Identifier: AGPL-3.0-only
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../settings/primitives";
import { FitText } from "./FitText";

/** A row of a page's one list of what waits for the person (UX-SKILL-25,
 *  UX-SKILL-42). It reads top to bottom: what yes does (the title, shorter on
 *  a narrow row), the short lines under it, then its buttons in one row under
 *  the text, and what opens under all of them. */
export function Row({ rowKey, titleId, title, actions, narrowActions, open, children, extra }: {
  readonly rowKey: string;
  readonly titleId: string;
  /** The title, then shorter wordings for a narrow row. */
  readonly title: string | readonly string[];
  readonly actions?: ReactNode;
  /** Shorter buttons for when `actions` would wrap onto a second line. */
  readonly narrowActions?: ReactNode;
  readonly open: boolean;
  /** Shown when the row is open, under its buttons. */
  readonly children?: ReactNode;
  /** Always shown under the title. */
  readonly extra?: ReactNode;
}) {
  const narrow = useWraps(!!narrowActions);
  return (
    <li className="rules-need-row" data-row={rowKey} data-open={open || undefined} tabIndex={-1}>
      <FitText as="span" className="rules-need-title" id={titleId} texts={typeof title === "string" ? [title] : title} />
      {extra}
      {actions && <div className="rules-need-actions" ref={narrow.ref}>{narrow.on ? narrowActions : actions}</div>}
      {open && <div className="rules-need-body">{children}</div>}
    </li>
  );
}

/** A child starts below where another ends: the row took a second line. */
function wraps(element: HTMLElement): boolean {
  const boxes = [...element.children].map((child) => child.getBoundingClientRect()).filter((box) => box.height > 0);
  return boxes.some((box) => boxes.some((other) => box.top >= other.bottom - 1));
}

/** Whether a row of buttons would wrap: then the shorter buttons show,
 *  until the row gets wider again. */
function useWraps(enabled: boolean) {
  const ref = useRef<HTMLDivElement | null>(null);
  const [on, setOn] = useState(false);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!enabled || on || !element) return;
    if (wraps(element)) setOn(true);
  });
  useLayoutEffect(() => {
    const element = ref.current;
    if (!enabled || !element || typeof ResizeObserver === "undefined") return;
    let width = element.clientWidth;
    const observer = new ResizeObserver(() => {
      if (element.clientWidth <= width) { width = element.clientWidth; return; }
      width = element.clientWidth;
      setOn(false);
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [enabled]);
  return { ref, on };
}

export function ReviewToggle({ open, onToggle, label, text }: {
  readonly open: boolean; readonly onToggle: () => void; readonly label?: string;
  /** The closed button's word, when it is not Review ("Take in"). */
  readonly text?: string;
}) {
  const { t } = useTranslation();
  return <Button type="button" size="sm" variant={open ? "secondary" : "primary"} aria-expanded={open} aria-label={label}
    onClick={onToggle}>{open ? t("rulesSetup.banner.hide") : text ?? t("rulesSetup.banner.review")}</Button>;
}

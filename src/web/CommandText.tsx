// SPDX-License-Identifier: AGPL-3.0-only
import { useTranslation } from "react-i18next";
import "./notConnected.css";

const SPLIT = "\u0000";

/** A sentence whose `{{command}}` is shown as code, never as literal backticks. */
export function CommandText({ i18nKey, command, ...rest }: {
  readonly i18nKey: string;
  readonly command: string;
  readonly className?: string;
  readonly "data-testid"?: string;
}) {
  const { t } = useTranslation();
  const [before, after = ""] = (t as (key: string, options: object) => string)(i18nKey, {
    command: SPLIT,
    interpolation: { escapeValue: false },
  }).split(SPLIT);
  return (
    <p {...rest} className={`web-command ${rest.className ?? ""}`.trim()}>
      {before}
      <code>{command}</code>
      {after}
    </p>
  );
}

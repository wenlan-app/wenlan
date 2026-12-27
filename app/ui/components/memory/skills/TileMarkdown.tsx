// SPDX-License-Identifier: AGPL-3.0-only
// Skill and rule text read as Markdown, in the tab a Skills or Rules tile opens.
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import "./rulesSetup.css";

/** Text from the person's tools, read as Markdown. Raw HTML is never run,
 *  links are plain words and an image shows only its description. */
export function TileMarkdown({ text, name }: { readonly text: string; /** The tab's title: a first heading that only repeats it is left out. */ readonly name?: string }) {
  const first = /^#{1,2}[ \t]+(.+?)[ \t]*#*[ \t]*(?:\n|$)/u.exec(text);
  if (name && first && first[1].trim().toLowerCase() === name.trim().toLowerCase()) text = text.slice(first[0].length).replace(/^\n+/u, "");
  return <div className="rules-store-body tile-tab-body" dir="auto"><ReactMarkdown remarkPlugins={[remarkGfm]} components={{
    a: ({ children, href }) => <span className="rules-store-link" title={href}>{children}</span>,
    img: ({ alt }) => <span>{alt}</span>,
  }}>{text}</ReactMarkdown></div>;
}

// SPDX-License-Identifier: AGPL-3.0-only
import { Fragment, useMemo } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { markdownComponents } from "./ContentRenderer";
import { markdownDiff, markdownDiffFolded, rehypeDiffMarks } from "../../lib/markdownDiff";
import "./markdownDiff.css";

interface MarkdownDiffProps {
  before: string;
  after: string;
  /** Both sides marked in one text, or only the side named. */
  side: "unified" | "before" | "after";
  insStyle: React.CSSProperties;
  delStyle: React.CSSProperties;
  /** Long unchanged parts shrink to a button of this text, which calls `onShow`. */
  fold?: { label: string; onShow: () => void };
}

type MarkProps = React.HTMLAttributes<HTMLElement> & { node?: unknown; "data-diff"?: string };

/** A revision rendered the way the page reads, with the changed words marked:
 * headings, lists and emphasis show formatted instead of as `#` and `**`. */
export default function MarkdownDiff({ before, after, side, insStyle, delStyle, fold }: MarkdownDiffProps) {
  const folded = fold !== undefined;
  // The text between the long unchanged runs, each shown on its own; the fold is a button between them.
  const pieces = useMemo(
    () => folded ? markdownDiffFolded(before, after, side) : [markdownDiff(before, after, side)],
    [before, after, side, folded],
  );
  const components = useMemo(
    () => ({
      ...markdownComponents,
      // A strikethrough the page itself has stays a plain <del>.
      ins: ({ node: _node, ...props }: MarkProps) =>
        props["data-diff"] ? <ins {...props} style={insStyle} /> : <ins {...props} />,
      del: ({ node: _node, ...props }: MarkProps) =>
        props["data-diff"] ? <del {...props} style={delStyle} /> : <del {...props} />,
    }),
    [insStyle, delStyle],
  );
  return (
    <div className="content-renderer markdown-diff">
      {pieces.map((piece, index) => (
        <Fragment key={index}>
          {index > 0 && <button type="button" className="markdown-diff-fold" onClick={fold?.onShow}>{fold?.label}</button>}
          {piece !== "" && (
            <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeDiffMarks]} components={components}>
              {piece}
            </ReactMarkdown>
          )}
        </Fragment>
      ))}
    </div>
  );
}

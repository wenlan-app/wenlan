// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, useContext, useState } from "react";
import { useTranslation } from "react-i18next";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  classifyContent,
  prepareForRender,
  extractPreview,
  normalizeContent,
} from "../../lib/contentClassifier";
import { CITATION_ANCHOR_PREFIX } from "../../lib/pageCitations";
import { ReferenceLink } from "./links/ReferenceLink";
import { referenceTargetFromHref } from "./links/referenceTypes";
import { displayUrl, isBareUrlLink } from "../../lib/displayUrl";
import { isFollowedAnywhere } from "../../lib/materialCards";
import MermaidDiagram from "./MermaidDiagram";
import { remarkReadingWikilinks, type ResolvedReadingWikilink } from "../../lib/readingWikilinks";
import { attachmentKind, attachmentName, attachmentUrl, embedDidNotLoad, lookAgainForMissingEmbeds, mediaEmbedIsMissing, mediaEmbedUrl, parseMediaEmbed, soundName, useAttachmentsDir, useEmbedAnswers, videoSource } from "../../lib/pageAttachments";
import { MaterialCard, MaterialFile, TextFileState } from "./page/MaterialCard";
import { remarkCallouts, remarkObsidianEmbeds } from "../../lib/readingObsidian";

interface ContentRendererProps {
  content: string;
  structuredFields?: string | null;
  /** "lede" renders bare paragraphs so the surrounding pull-quote styles apply. */
  variant: "card" | "detail" | "lede";
  className?: string;
  /** Render #citation:k links as inline chips (page detail). */
  renderCitation?: (occurrence: number) => React.ReactNode;
  /** Imported source previews must not load remote images while being read. */
  allowImages?: boolean;
  /**
   * Render the Markdown exactly as written: no line normalisation or label
   * bolding, so a page someone wrote keeps its tables and spacing.
   */
  preserveMarkdown?: boolean;
  /**
   * Rewrites `[[wikilinks]]` in prose text after parsing; code stays literal.
   * Returning null leaves that link as written.
   */
  resolveWikilink?: (inner: string) => ResolvedReadingWikilink | null;
}

interface HastNode {
  type?: string;
  tagName?: string;
  value?: string;
  properties?: { className?: unknown };
  children?: HastNode[];
}

/** The source of a fenced ```mermaid block, or null for any other <pre>. */
function mermaidSource(node: HastNode | undefined): string | null {
  const code = node?.children?.find((child) => child.type === "element");
  const classes = code?.tagName === "code" ? code.properties?.className : undefined;
  if (!Array.isArray(classes) || !classes.includes("language-mermaid")) return null;
  const text = (code?.children ?? []).map((child) => child.value ?? "").join("");
  return text.trim() ? text : null;
}

/** An image, video or sound a page shows from the pages folder's `_attachments/`;
 * any other image link renders as before. */
export function MarkdownImage({ src, alt, embed, width }: { src?: string; alt?: string; embed?: string; width?: number }) {
  if (embed) return <EmbedMedia inner={embed} alt={alt ?? ""} width={width} />;
  const name = attachmentName(src);
  if (!name) return <img src={src} alt={alt ?? ""} />;
  return <AttachmentMedia src={src!} name={name} alt={alt ?? ""} />;
}

function PageSound({ url, name, onError }: { url: string; name: string; onError?: () => void }) {
  return <span className="page-attachment-audio">
    <span aria-hidden="true">{name}</span>
    <audio src={url} controls preload="metadata" aria-label={name} onError={onError} />
  </span>;
}

function AttachmentMedia({ src, name, alt }: { src: string; name: string; alt: string }) {
  const { t } = useTranslation();
  const url = attachmentUrl(src, useAttachmentsDir());
  const [failed, setFailed] = useState<string | null>(null);
  if (!url) return <span className="page-attachment-pending">{alt}</span>;
  if (failed === url) {
    return <span className="page-attachment-unshown">{t("pageAttachments.unshown", { name: soundName(alt, name) })}</span>;
  }
  const kind = attachmentKind(name);
  const onError = () => setFailed(url);
  if (kind === "audio") return <PageSound url={url} name={soundName(alt, name)} onError={onError} />;
  return kind === "video" ? (
    <video className="page-attachment page-attachment-video" src={videoSource(url)} controls preload="metadata" aria-label={alt || name} onError={onError} />
  ) : (
    <img className="page-attachment" src={url} alt={alt} loading="lazy" decoding="async" onError={onError} />
  );
}

/** An Obsidian embed, `![[name.png]]`, found anywhere in the pages folder. */
/** The page being read, so `![[name]]` embeds can be found anywhere in the
 *  pages folder. */
export const EmbedPageContext = createContext<string | null>(null);

function EmbedMedia({ inner, alt, width }: { inner: string; alt: string; width?: number }) {
  const { t } = useTranslation();
  useAttachmentsDir();
  useEmbedAnswers();
  const pageId = useContext(EmbedPageContext);
  const embed = parseMediaEmbed(inner);
  const [failed, setFailed] = useState<string | null>(() => {
    if (embed) lookAgainForMissingEmbeds(pageId, embed);
    return null;
  });
  const url = embed ? mediaEmbedUrl(embed, pageId) : null;
  if (embed && (url ? url === failed : mediaEmbedIsMissing(embed, pageId))) {
    return <span className="page-attachment-unshown">{t("pageAttachments.unshown", { name: soundName(embed.alt, embed.name) })}</span>;
  }
  if (!embed || !url) return <span className="page-attachment-pending">{`![[${inner}]]`}</span>;
  const didNotLoad = () => { embedDidNotLoad(url); setFailed(url); };
  const style = width ? { width: `${width}px` } : undefined;
  if (embed.kind === "audio") {
    return <PageSound url={url} name={soundName(embed.alt, embed.name)} onError={didNotLoad} />;
  }
  return embed.kind === "video" ? (
    <video className="page-attachment page-attachment-video" src={videoSource(url)} controls preload="metadata" aria-label={alt} style={style} onError={didNotLoad} />
  ) : (
    <img className="page-attachment" src={url} alt={alt} loading="lazy" decoding="async" style={style} onError={didNotLoad} />
  );
}

export const markdownComponents = {
  img: ({ src, alt, node }: { src?: string; alt?: string; node?: { properties?: Record<string, unknown> } }) => {
    const embed = node?.properties?.dataEmbed;
    const width = Number(node?.properties?.width) || undefined;
    return <MarkdownImage src={src} alt={alt} embed={typeof embed === "string" ? embed : undefined} width={width} />;
  },
  div: ({ node, className, children }: { node?: { properties?: Record<string, unknown> }; className?: string; children?: React.ReactNode }) => {
    const card = node?.properties?.dataMaterial;
    return typeof card === "string"
      ? <MaterialCard card={JSON.parse(card) as { cover: boolean; paths: string[]; dropped: boolean }}>{children}</MaterialCard>
      : <div className={className}>{children}</div>;
  },
  pre: ({ node, children }: { node?: HastNode; children?: React.ReactNode }) => {
    const source = mermaidSource(node);
    return source !== null ? <MermaidDiagram source={source} /> : <pre>{children}</pre>;
  },
  p: ({ children, className }: { children?: React.ReactNode; className?: string }) => (
    <p
      className={className}
      style={{
        fontFamily: "var(--mem-font-body)",
        fontSize: "var(--content-body-size, 14px)",
        lineHeight: "var(--content-body-leading, 1.7)",
        color: "var(--mem-text)",
        marginBottom: "var(--content-para-gap, 0.75em)",
      }}
    >
      {children}
    </p>
  ),
  strong: ({ children }: { children?: React.ReactNode }) => (
    <strong
      style={{
        color: "var(--mem-text)",
        fontWeight: 600,
      }}
    >
      {children}
    </strong>
  ),
  li: ({ children }: { children?: React.ReactNode }) => (
    <li
      style={{
        fontFamily: "var(--mem-font-body)",
        fontSize: "var(--content-body-size, 14px)",
        lineHeight: "var(--content-body-leading, 1.7)",
        color: "var(--mem-text)",
        paddingLeft: "0.25em",
      }}
    >
      {children}
    </li>
  ),
  ul: ({ children }: { children?: React.ReactNode }) => (
    <ul
      style={{
        listStyleType: "disc",
        paddingLeft: "1.5em",
        color: "var(--mem-text-tertiary)",
        marginBottom: "var(--content-para-gap, 0.75em)",
      }}
    >
      {children}
    </ul>
  ),
  ol: ({ children }: { children?: React.ReactNode }) => (
    <ol
      style={{
        listStyleType: "decimal",
        paddingLeft: "1.5em",
        color: "var(--mem-text-tertiary)",
        marginBottom: "var(--content-para-gap, 0.75em)",
      }}
    >
      {children}
    </ol>
  ),
  a: ({ href, children }: { href?: string; children?: React.ReactNode }) => (
    referenceTargetFromHref(href)
      ? <ReferenceLink href={href!}>{children}</ReferenceLink>
      : <a
          href={href}
          target={href?.startsWith("#") ? undefined : "_blank"}
          rel="noopener noreferrer"
          title={isBareUrlLink(href, children) ? href : undefined}
        >
          {isBareUrlLink(href, children) ? displayUrl(children) : children}
        </a>
  ),
  h1: ({ children }: { children?: React.ReactNode }) => (
    <h1
      style={{
        fontFamily: "var(--mem-font-heading)",
        fontSize: "var(--content-h1-size, 18px)",
        fontWeight: 500,
        color: "var(--mem-text)",
        marginTop: "1em",
        marginBottom: "0.5em",
      }}
    >
      {children}
    </h1>
  ),
  h2: ({ children }: { children?: React.ReactNode }) => (
    <h2
      style={{
        fontFamily: "var(--mem-font-heading)",
        fontSize: "var(--content-h2-size, 16px)",
        fontWeight: 500,
        color: "var(--mem-text)",
        marginTop: "var(--content-heading-gap, 1em)",
        marginBottom: "0.5em",
      }}
    >
      {children}
    </h2>
  ),
  h3: ({ children }: { children?: React.ReactNode }) => (
    <h3
      style={{
        fontFamily: "var(--mem-font-heading)",
        fontSize: "var(--content-h3-size, 14px)",
        fontWeight: 600,
        color: "var(--mem-text)",
        marginTop: "0.75em",
        marginBottom: "0.25em",
      }}
    >
      {children}
    </h3>
  ),
  code: ({
    node,
    children,
    className,
  }: {
    node?: { properties?: Record<string, unknown> };
    children?: React.ReactNode;
    className?: string;
  }) => {
    const file = node?.properties?.dataMaterialFile;
    if (typeof file === "string") return <MaterialFile path={file}>{children}</MaterialFile>;
    if (!className) {
      // A code block ends its text with a new line, and names no file.
      const path = typeof children === "string" && !children.endsWith("\n") ? children.trim() : "";
      return <>
        <code
          style={{
            fontFamily: "var(--mem-font-mono)",
            fontSize: "var(--content-code-size, 12px)",
            backgroundColor: "var(--mem-hover)",
            padding: "0.15em 0.4em",
            borderRadius: "var(--mem-r-3)",
          }}
        >
          {children}
        </code>
        {isFollowedAnywhere(path) && <TextFileState path={path} />}
      </>;
    }
    return (
      <code
        className={className}
        style={{
          fontFamily: "var(--mem-font-mono)",
          fontSize: "var(--content-code-size, 12px)",
        }}
      >
        {children}
      </code>
    );
  },
};

function CardPreview({
  content,
  structuredFields,
}: {
  content: string;
  structuredFields?: string | null;
}) {
  if (!content.trim()) {
    return (
      <span style={{ color: "var(--mem-text-tertiary)", fontStyle: "italic" }}>
        No content
      </span>
    );
  }

  const normalized = normalizeContent(content);
  const shape = classifyContent(normalized, structuredFields);
  const preview = extractPreview(normalized, shape);
  // A card shows one line or sentence: "…" says there is more to open.
  const more = (shown: string, whole = normalized) => {
    const at = whole.indexOf(shown);
    return at >= 0 && whole.slice(at + shown.length).trim() ? " …" : "";
  };

  if (preview === null) {
    const firstLine = content.trim().split("\n")[0];
    return <>{firstLine}{more(firstLine, content)}</>;
  }

  if (typeof preview === "object") {
    return (
      <>
        <strong style={{ fontWeight: 600 }}>{preview.key}:</strong>{" "}
        {preview.value}{more(preview.value)}
      </>
    );
  }

  // For prose-like single-facts with multiple sentences, show only the first sentence
  if (shape === "single-fact" && preview.includes(". ")) {
    const sentence = preview.slice(0, preview.indexOf(". ") + 1);
    return <>{sentence}{more(sentence)}</>;
  }

  return <>{preview}{more(preview)}</>;
}

export default function ContentRenderer({
  content,
  structuredFields,
  variant,
  className,
  renderCitation,
  allowImages = true,
  preserveMarkdown = false,
  resolveWikilink,
}: ContentRendererProps) {
  if (variant === "card") {
    return (
      <span className={className}>
        <CardPreview content={content} structuredFields={structuredFields} />
      </span>
    );
  }

  if (!content.trim()) {
    return (
      <p
        style={{
          color: "var(--mem-text-tertiary)",
          fontStyle: "italic",
          fontFamily: "var(--mem-font-body)",
          fontSize: "14px",
        }}
      >
        No content
      </p>
    );
  }

  let prepared = content;
  if (!preserveMarkdown) {
    const normalized = normalizeContent(content);
    prepared = prepareForRender(normalized, classifyContent(normalized, structuredFields));
  }

  const baseComponents =
    variant === "lede"
      ? {
          ...markdownComponents,
          p: ({ children }: { children?: React.ReactNode }) => <p>{children}</p>,
        }
      : markdownComponents;
  const components = renderCitation
    ? {
        ...baseComponents,
        a: (props: { href?: string; children?: React.ReactNode }) => {
          const href = props.href ?? "";
          if (href.startsWith(CITATION_ANCHOR_PREFIX)) {
            const k = Number(href.slice(CITATION_ANCHOR_PREFIX.length));
            if (Number.isInteger(k) && k > 0) return <>{renderCitation(k)}</>;
          }
          return markdownComponents.a(props);
        },
      }
    : baseComponents;

  return (
    <div className={["content-renderer", className].filter(Boolean).join(" ")}>
      <ReactMarkdown remarkPlugins={resolveWikilink
        ? [remarkGfm, remarkCallouts, remarkObsidianEmbeds, [remarkReadingWikilinks, { source: prepared, resolve: resolveWikilink }]]
        : [remarkGfm, remarkCallouts, remarkObsidianEmbeds]} components={allowImages ? components : {
        ...components,
        img: ({ alt }: { alt?: string }) => <span>{alt}</span>,
      }}>
        {prepared}
      </ReactMarkdown>
    </div>
  );
}

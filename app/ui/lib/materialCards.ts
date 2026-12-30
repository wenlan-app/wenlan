// SPDX-License-Identifier: AGPL-3.0-only
import { GFM, parser } from "@lezer/markdown";

/**
 * Material cards: `> [!material] Title`, then a line of detail, a preview
 * image and the full path of each original in backticks. The page stays plain
 * Markdown; the reading view draws neighbouring cards side by side and shows a
 * file's name at most, never its path, because Wenlan follows it itself.
 */
interface CardNode {
  type: string;
  value?: string;
  children?: CardNode[];
  data?: { hName?: string; hProperties?: Record<string, unknown> };
}

/** A full path on this computer, as `is_full_path` in wenlan-core reads it. */
export function isFullPath(text: string): boolean {
  return /^(?:~?\/[^\\/]|[A-Za-z]:[\\/].)/.test(text);
}

/** The extensions `media_type` in wenlan-types knows. */
const MEDIA = {
  image: ["png", "jpg", "jpeg", "gif", "webp", "avif", "heic"],
  video: ["mp4", "m4v", "mov", "webm"],
  audio: ["mp3", "m4a", "wav", "flac", "ogg", "aac"],
} as const;

export function mediaKind(name: string): keyof typeof MEDIA | null {
  const extension = /\.([a-z0-9]+)$/i.exec(name)?.[1].toLowerCase() ?? "";
  return (Object.keys(MEDIA) as (keyof typeof MEDIA)[]).find((kind) => (MEDIA[kind] as readonly string[]).includes(extension)) ?? null;
}

/** Whether Wenlan follows this path wherever a page names it, not only on a card. */
export const isFollowedAnywhere = (path: string) => isFullPath(path) && mediaKind(path) !== null;

const markdown = parser.configure(GFM);

const EMBED_LINE = /^!\[\[[^\]\n]+\]\]$/;
const isPath = (node: CardNode) => node.type === "inlineCode" && isFullPath((node.value ?? "").trim());
const isGap = (node: CardNode) => node.type === "text" && !/[^\s,;·、，]/.test(node.value ?? "");
/** The paths of a node, also in bold or a link, as `named_files` in wenlan-core reads them. */
const pathsIn = (node: CardNode): string[] =>
  isPath(node) ? [node.value!.trim()] : (node.children ?? []).flatMap(pathsIn);
/** Whether a node is nothing but paths. */
const isOnlyPaths = (node: CardNode): boolean =>
  isPath(node) || (pathsIn(node).length > 0 && node.children!.every((child) => isGap(child) || isOnlyPaths(child)));

/** The steps of a path; only a Windows one goes by backslashes. */
const stepsOf = (path: string) => path.split(/^[A-Za-z]:/.test(path) ? /[\\/]+/ : /\/+/).filter(Boolean);

/** What a card calls its files: the name, with as many folders in front as tell two of one name apart. */
export function fileNames(paths: readonly string[]): string[] {
  const all = paths.map(stepsOf);
  return all.map((steps, index) => {
    const last = (from: string[], count: number) => from.slice(-count).join("/");
    let count = 1;
    while (count < steps.length && all.some((other, at) => at !== index && last(other, count) === last(steps, count))) count += 1;
    return last(steps, count);
  });
}

/** A paragraph's children, one list per line. */
export function linesOf(children: readonly CardNode[]): CardNode[][] {
  const lines: CardNode[][] = [[]];
  for (const child of children) {
    if (child.type === "break") {
      lines.push([]);
    } else if (child.type === "text") {
      (child.value ?? "").split("\n").forEach((value, index) => {
        if (index > 0) lines.push([]);
        if (value) lines[lines.length - 1].push({ ...child, value });
      });
    } else {
      lines[lines.length - 1].push(child);
    }
  }
  return lines;
}

/** What starts a card's `Dropped` line, up to its reason, as `dropped_line` in wenlan-core reads it. */
const DROPPED = /^\s*(?:dropped(?: for [^:：]+)?|(?:弃用|棄用)(?:[，,]?改用[^:：]+)?)\s*(?:[:：]|[.。]?\s*$)/i;
/** Its words, without the paths. */
const wordsOf = (node: CardNode): string => isPath(node) ? "" : node.value ?? (node.children ?? []).map(wordsOf).join("");

/** The line with what it starts with set in bold. */
function droppedLine(line: CardNode[]): CardNode[] {
  const [first, ...rest] = line;
  const label = first.type === "text" ? DROPPED.exec(first.value ?? "")?.[0] : undefined;
  if (!label) return line;
  const after = first.value!.slice(label.length);
  return [{ type: "strong", children: [{ type: "text", value: label }] }, ...(after ? [{ ...first, value: after }] : []), ...rest];
}

/** A path in a line of words, drawn as a file: `materialCard` gives it its name. */
function fileNode(path: string, card: ShownCard, inLink = false): CardNode {
  // A link cannot hold a button, so there it is only the name.
  const file: CardNode = inLink
    ? { type: "text", value: path }
    : { type: "inlineCode", value: path, data: { hProperties: { dataMaterialFile: path } } };
  card.files.push(file);
  return file;
}

/** The node with every path in it drawn as a file. */
function withFiles(node: CardNode, card: ShownCard, inLink = false): CardNode {
  if (isPath(node)) return fileNode(node.value!.trim(), card, inLink);
  if (!node.children) return node;
  const link = inLink || node.type === "link" || node.type === "linkReference";
  return { ...node, children: node.children.map((child) => withFiles(child, card, link)) };
}

/**
 * What the card shows of one node: a line that is only paths goes, and the
 * first line that is only a picture becomes the cover.
 */
function shownPart(node: CardNode, card: ShownCard): CardNode | null {
  if (!node.children) return node;
  // These hold words directly, with no paragraph around them.
  if (node.type === "heading" || node.type === "tableCell") {
    card.paths.push(...pathsIn(node));
    return withFiles(node, card);
  }
  if (node.type !== "paragraph") {
    const children = node.children.flatMap((child) => shownPart(child, card) ?? []);
    return children.length || !node.children.length ? { ...node, children } : null;
  }
  const kept: CardNode[] = [];
  for (const line of linesOf(node.children)) {
    card.paths.push(...line.flatMap(pathsIn));
    const words = line.filter((part) => !isGap(part));
    if (words.every(isOnlyPaths)) continue;
    // A place for a path that is not filled in yet, as the "/" menu leaves it.
    if (words.length === 1 && words[0].type === "text" && words[0].value!.trim() === "``") continue;
    const only = words.length === 1 ? words[0] : null;
    if (!card.cover && only && (only.type === "image" || (only.type === "text" && EMBED_LINE.test((only.value ?? "").trim())))) {
      card.cover = only.type === "image" ? only : { ...only, value: only.value!.trim() };
      continue;
    }
    if (kept.length) kept.push({ type: "break" });
    const dropped = DROPPED.test(line.map(wordsOf).join(""));
    card.dropped ||= dropped;
    const drawn = line.map((part) => withFiles(part, card));
    kept.push(...(dropped ? droppedLine(drawn) : drawn));
  }
  return kept.length ? { ...node, children: kept } : null;
}

interface ShownCard {
  cover: CardNode | null;
  paths: string[];
  /** The files drawn in a line of words. */
  files: CardNode[];
  dropped: boolean;
}

const element = (className: string, children: CardNode[], properties: Record<string, unknown> = {}): CardNode => ({
  type: "materialCard",
  data: { hName: "div", hProperties: { className: [className], ...properties } },
  children,
});

/** Draw one card from its title and what the callout holds below it. */
export function materialCard(title: CardNode[], body: CardNode[]): CardNode {
  const card: ShownCard = { cover: null, paths: [], files: [], dropped: false };
  card.paths.push(...title.flatMap(pathsIn));
  const titleShown = title.filter((node) => !isOnlyPaths(node)).map((node) => withFiles(node, card));
  const shown: CardNode[] = [];
  // Where the names go: after the lines the first bare path is in, or before its list.
  let filesAt: number | undefined;
  for (const node of body) {
    const alone = card.paths.length > card.files.length;
    const before = shown.length;
    shown.push(...[shownPart(node, card) ?? []].flat());
    if (!alone && card.paths.length > card.files.length) filesAt = node.type === "list" ? before : shown.length;
  }
  const paths = [...new Set(card.paths)];
  // One file needs no name beside the card's own; several are told apart by theirs.
  if (paths.length > 1) {
    const inWords = new Set(card.files.map((file) => file.value));
    const rest = paths.filter((path) => !inWords.has(path)).map((path) => fileNode(path, card));
    if (rest.length) shown.splice(filesAt ?? shown.length, 0, { type: "paragraph", data: { hProperties: { className: ["material-card__files"] } }, children: rest });
  }
  const names = fileNames(paths);
  for (const file of card.files) file.value = names[paths.indexOf(file.value!)];
  const heading: CardNode = {
    type: "paragraph",
    data: { hProperties: { className: ["material-card__title"] } },
    children: titleShown,
  };
  return element(
    "material-card",
    [
      ...(card.cover ? [element("material-card__cover", [card.cover])] : []),
      element("material-card__body", [heading, ...shown]),
    ],
    { dataMaterial: JSON.stringify({ cover: card.cover !== null, paths, dropped: card.dropped }) },
  );
}

/** Put neighbouring cards in one grid. */
export function groupMaterialCards(children: CardNode[]): CardNode[] {
  const out: CardNode[] = [];
  for (const child of children) {
    if (!child.data?.hProperties?.dataMaterial) {
      out.push(child);
      continue;
    }
    const last = out[out.length - 1];
    if (last?.type === "materialGrid") last.children!.push(child);
    else out.push({ ...element("material-grid", [child]), type: "materialGrid" });
  }
  return out;
}

/**
 * What `requestPageSection` waits for to open a page at one of its cards. The
 * title may come as drawn or as written, so Markdown marks do not count.
 */
export const cardSection = (title: string) => `[!material] ${title.replace(/[*_`]/g, "").trim()}`;

/** The `cardSection` of a card's first line as written, or null for any other line. */
export function cardSectionOf(line: string): string | null {
  const title = /^ {0,3}>\s*\[!material\][+-]?(.*)$/i.exec(line)?.[1];
  return title === undefined ? null : cardSection(title);
}

/** Whether a page may name an original file, so its files are worth asking about. */
export function namesFiles(content: string): boolean {
  return hasMaterialCards(content) || content.split("`").some((piece) => isFollowedAnywhere(piece.trim()));
}

function hasMaterialCards(content: string): boolean {
  return /\[!material\]/i.test(content);
}

/** The page with each card's Markdown put through `change`. */
function eachCard(content: string, change: (card: string) => string): string {
  return content.split(/\n(?!\s{0,3}>)/).map((block) => {
    if (!hasMaterialCards(block)) return block;
    // Two cards with only a `>` line between them are one callout; a new mark starts the next.
    return block.split(/(?=^\s{0,3}>\s*\[!)/m).map((part) => (hasMaterialCards(part) ? change(part) : part)).join("");
  }).join("\n");
}

/** The Markdown of the card that names `path`. */
function cardOf(content: string, path: string): string | null {
  let found: string | null = null;
  eachCard(content, (card) => {
    if (card.includes(`\`${path}\``)) found ??= card;
    return card;
  });
  return found;
}

/** The first line of the card that names `path`, as written after its `>`. */
export function headingOf(content: string, path: string): string | null {
  return /\[!material\].*/i.exec(cardOf(content, path) ?? "")?.[0].trimEnd() ?? null;
}

/** The preview the card of `path` shows, as an `_attachments/` link or an `![[embed]]`. */
export function coverOf(content: string, path: string): { src?: string; embed?: string } | null {
  const card = cardOf(content, path) ?? "";
  const embed = /!\[\[([^\]\n]+)\]\]/.exec(card);
  if (embed) return { embed: embed[1] };
  const link = /!\[[^\]\n]*\]\((?:<([^>\n]+)>|([^)\s]+))/.exec(card);
  return link ? { src: link[1] ?? link[2] } : null;
}

/** A path as the person typed or pasted it; Windows copies one in quotes. */
export function typedPath(text: string): string {
  return text.trim().replace(/^(["'])(.*)\1$/, "$2").trim();
}

/** The page with an original's new place wherever it names it, or null when it does not name the old one. */
export function withNewPath(content: string, from: string, to: string): string | null {
  if (!isFullPath(to) || /[`\n]/.test(to)) return null;
  let moved = "";
  let done = 0;
  let table = false;
  // What a code block holds is an example, not a file the page names.
  markdown.parse(content).iterate({
    enter: ({ name, node }) => {
      if (name === "Table") table = true;
      if (name !== "InlineCode") return;
      const [start, end] = [node.firstChild!.to, node.lastChild!.from];
      // One that wraps over two lines reads as if it had a space there.
      const written = content.slice(start, end).replace(/\r?\n/g, " ");
      // A `|` in a table cell is written `\|`.
      if ((table ? written.replace(/\\\|/g, "|") : written).trim() !== from) return;
      moved += content.slice(done, start) + (table ? to.replace(/\|/g, "\\|") : to);
      done = end;
    },
    leave: ({ name }) => { if (name === "Table") table = false; },
  });
  return done ? moved + content.slice(done) : null;
}

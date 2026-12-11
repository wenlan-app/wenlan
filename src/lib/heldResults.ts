/**
 * The first `n` results Wenlan hands out, then every memory on hold that the
 * person's own search added after them (UX-MEM-7). The daemon returns held
 * matches after the page, beyond its `limit` and bounded by that same limit,
 * so cutting the list to a fixed length would drop exactly those.
 */
export function firstWithHeld<T extends { on_hold?: string | null }>(results: T[], n: number): T[] {
  return [...results.filter((r) => !r.on_hold).slice(0, n), ...results.filter((r) => r.on_hold)];
}

/**
 * A hold reason as plain words, for a tooltip: without its closing full stop
 * (the sentence it goes into has one) and without the backticks a tool's
 * note may put around code.
 */
export function holdReasonText(reason: string): string {
  return reason.replace(/[.。]\s*$/u, "").replace(/`([^`\n]+)`/gu, "$1");
}

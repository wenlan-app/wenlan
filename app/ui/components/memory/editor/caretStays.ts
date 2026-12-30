// SPDX-License-Identifier: AGPL-3.0-only
import { ViewPlugin } from "@codemirror/view";

/** Marks drawn around the first words within 200 ms of the text taking the
 *  focus send the browser's caret to the start, and CodeMirror 6.43 then takes
 *  it as already in place (`readSelectionRange` in its DOM observer). The next
 *  letter would land at the start: put the caret back where it was. */
export const caretStays = ViewPlugin.define(() => ({
  docViewUpdate(view) {
    const { empty, head } = view.state.selection.main;
    if (!empty || head === 0 || !view.hasFocus || view.composing || view.compositionStarted) return;
    const shown = view.contentDOM.ownerDocument.getSelection();
    if (!shown?.focusNode || !shown.isCollapsed || !view.contentDOM.contains(shown.focusNode)) return;
    if (view.posAtDOM(shown.focusNode, shown.focusOffset) !== 0) return;
    const { node, offset } = view.domAtPos(head);
    shown.collapse(node, offset);
  },
}));

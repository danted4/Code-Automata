/**
 * Keeps everything behind a full-window panel out of reach (the update progress panel). Radix
 * portals its dialogs, selects and focus guards to `body`, and the toasts live there too, so making
 * only `#root` inert would leave them reachable with the keyboard: every other child of `body` is
 * made inert instead, including ones added while the panel shows.
 *
 * The `inert` attribute is used, not the property: it behaves the same in browsers and can be
 * observed in jsdom.
 */

/** Make every child of `body` except `panel` inert, also ones added later. Returns the undo. */
export function blockBehind(panel: HTMLElement, body: HTMLElement = document.body): () => void {
  // Only what this call made inert is restored: something already inert belongs to someone else.
  const blocked: Element[] = [];
  const block = (node: Node) => {
    if (!(node instanceof Element) || node === panel || node.hasAttribute('inert')) return;
    node.setAttribute('inert', '');
    blocked.push(node);
  };

  Array.from(body.children).forEach(block);
  const observer = new MutationObserver((records) => {
    for (const record of records) record.addedNodes.forEach(block);
  });
  observer.observe(body, { childList: true });

  // `inert` stops focus and clicks, not keys heard on the document: Radix closes a dialog on an
  // Escape it hears there (capture phase). The window's capture phase comes first, so keys stop
  // here. Nothing is prevented, so the app menu's shortcuts still work.
  const view = panel.ownerDocument.defaultView;
  const swallow = (e: KeyboardEvent) => e.stopImmediatePropagation();
  view?.addEventListener('keydown', swallow, true);
  view?.addEventListener('keyup', swallow, true);

  const active = panel.ownerDocument.activeElement;
  // Focus goes back here when the panel goes (a failed install leaves the app running).
  const previous = active instanceof HTMLElement && !panel.contains(active) ? active : null;
  previous?.blur();
  if (!panel.contains(panel.ownerDocument.activeElement)) panel.focus();

  return () => {
    observer.disconnect();
    view?.removeEventListener('keydown', swallow, true);
    view?.removeEventListener('keyup', swallow, true);
    for (const element of blocked) element.removeAttribute('inert');
    if (previous?.isConnected) previous.focus();
  };
}

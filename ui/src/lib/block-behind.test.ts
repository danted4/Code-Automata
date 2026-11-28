// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { blockBehind as block } from './block-behind';

// Every call's observer is stopped after its test, or it would block the next test's children.
const undos: (() => void)[] = [];
function blockBehind(panel: HTMLElement): () => void {
  const undo = block(panel);
  undos.push(undo);
  return undo;
}

function child(id: string): HTMLElement {
  const el = document.createElement('div');
  el.id = id;
  document.body.appendChild(el);
  return el;
}

afterEach(() => {
  undos.splice(0).forEach((undo) => undo());
  document.body.replaceChildren();
});

describe('blockBehind', () => {
  it('makes #root and a body-level dialog inert, not the panel', () => {
    const root = child('root');
    const dialog = child('dialog');
    const panel = child('panel');
    blockBehind(panel);
    expect(root.hasAttribute('inert')).toBe(true);
    expect(dialog.hasAttribute('inert')).toBe(true);
    expect(panel.hasAttribute('inert')).toBe(false);
  });

  it('makes a child added later inert', async () => {
    const panel = child('panel');
    blockBehind(panel);
    const toast = child('toast');
    await vi.waitFor(() => expect(toast.hasAttribute('inert')).toBe(true));
  });

  it('moves focus out of what it blocks onto the panel', () => {
    child('root').appendChild(document.createElement('button'));
    const button = document.querySelector('button')!;
    button.focus();
    const panel = child('panel');
    panel.tabIndex = -1;
    blockBehind(panel);
    expect(document.activeElement).toBe(panel);
  });

  it('keeps keys from listeners on the document, such as a dialog closing on Escape', () => {
    const heard: string[] = [];
    const listener = (e: KeyboardEvent) => heard.push(e.key);
    // Where Radix listens for Escape.
    document.addEventListener('keydown', listener, { capture: true });
    try {
      const panel = child('panel');
      const undo = blockBehind(panel);
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      expect(heard).toEqual([]);
      undo();
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      expect(heard).toEqual(['Escape']);
    } finally {
      document.removeEventListener('keydown', listener, { capture: true });
    }
  });

  it('gives focus back when the panel goes', () => {
    child('root').appendChild(document.createElement('button'));
    const button = document.querySelector('button')!;
    button.focus();
    const panel = child('panel');
    panel.tabIndex = -1;
    const undo = blockBehind(panel);
    expect(document.activeElement).toBe(panel);
    undo();
    expect(document.activeElement).toBe(button);
  });

  it('undoes only what it did, and stops observing', async () => {
    const root = child('root');
    const other = child('other');
    other.setAttribute('inert', '');
    const panel = child('panel');
    const undo = blockBehind(panel);
    const late = child('late');
    await vi.waitFor(() => expect(late.hasAttribute('inert')).toBe(true));
    undo();
    expect(root.hasAttribute('inert')).toBe(false);
    expect(late.hasAttribute('inert')).toBe(false);
    expect(other.hasAttribute('inert')).toBe(true);
    const after = child('after');
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(after.hasAttribute('inert')).toBe(false);
  });
});

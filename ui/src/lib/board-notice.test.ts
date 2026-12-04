import { describe, expect, it } from 'vitest';
import { boardNotice } from './board-notice';

describe('boardNotice', () => {
  it('says nothing while the stream is open and the tasks loaded', () => {
    expect(boardNotice('open', null, null)).toBeNull();
  });

  it('says it is connecting while the stream is not open', () => {
    for (const s of ['closed', 'connecting'] as const) {
      expect(boardNotice(s, null, null)).toEqual({
        kind: 'connecting',
        text: 'Connecting to the Code-Automata server…',
      });
    }
  });

  it('gives the server’s reason when it refuses the project', () => {
    expect(boardNotice('refused', 'not a git repository', null)).toEqual({
      kind: 'refused',
      text: 'The server refused this project: not a git repository',
    });
    expect(boardNotice('refused', null, null)?.text).toMatch(/unknown reason$/);
  });

  it('puts a failed task load first, whatever the stream does', () => {
    expect(boardNotice('connecting', null, 'timed out')).toEqual({
      kind: 'load',
      text: 'Cannot load tasks: timed out. Retrying…',
    });
    expect(boardNotice('open', null, 'timed out')?.kind).toBe('load');
  });
});

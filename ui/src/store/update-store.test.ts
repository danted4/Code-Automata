import { beforeEach, describe, expect, it } from 'vitest';
import { useUpdateStore } from './update-store';

const downloading = (seq: number) => ({
  seq,
  event: {
    phase: 'downloading' as const,
    version: '3.2.1',
    downloaded: 10,
    total: 100,
    attempt: 1,
  },
});
const installing = (seq: number) => ({
  seq,
  event: { phase: 'installing' as const, version: '3.2.1' },
});

describe('useUpdateStore', () => {
  beforeEach(() => {
    useUpdateStore.setState({ event: null, seq: 0 });
  });

  it('keeps a newer step when an older message arrives', () => {
    useUpdateStore.getState().set(installing(5));
    useUpdateStore.getState().set(downloading(4));
    expect(useUpdateStore.getState().event).toEqual(installing(5).event);
    expect(useUpdateStore.getState().seq).toBe(5);
  });

  it('accepts the same message replayed', () => {
    useUpdateStore.getState().set(downloading(4));
    useUpdateStore.getState().set(downloading(4));
    expect(useUpdateStore.getState().event).toEqual(downloading(4).event);
    expect(useUpdateStore.getState().seq).toBe(4);
  });

  it('takes the replayed last message on a fresh page', () => {
    useUpdateStore.getState().set(installing(7));
    expect(useUpdateStore.getState().event).toEqual(installing(7).event);
    expect(useUpdateStore.getState().seq).toBe(7);
  });

  it('moves on to a newer message', () => {
    useUpdateStore.getState().set(downloading(4));
    useUpdateStore.getState().set(installing(5));
    expect(useUpdateStore.getState().event).toEqual(installing(5).event);
  });
});

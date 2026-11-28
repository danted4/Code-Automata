/**
 * The app's latest update event (desktop app only), from the channel `UpdateProgress` registers:
 * the progress panel and Settings' update section both read it. Messages are numbered by the app;
 * one older than the event held is ignored, so the panel never steps back (a reloaded page first
 * gets the last message replayed, and starts from 0, so it takes it).
 */

import { create } from 'zustand';
import type { UpdateEvent, UpdateMessage } from '@/lib/native';
import { isNewerUpdate } from '@/lib/update-progress';

interface UpdateState {
  event: UpdateEvent | null;
  /** The number of the message `event` came from; 0 before the first. */
  seq: number;
  set: (message: UpdateMessage) => void;
}

export const useUpdateStore = create<UpdateState>((set, get) => ({
  event: null,
  seq: 0,
  set: (message) => {
    if (!isNewerUpdate(get().seq, message)) return;
    set({ event: message.event, seq: message.seq });
  },
}));

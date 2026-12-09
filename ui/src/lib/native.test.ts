import { describe, expect, it } from 'vitest';
import { native, tauriNative, updateCheckMessage, type UpdateMessage } from './native';

function fakeInvoke(answers: Record<string, unknown>) {
  const calls: Array<[string, Record<string, unknown> | undefined]> = [];
  const call = async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
    calls.push([command, args]);
    const answer = answers[command];
    if (answer instanceof Error) throw answer;
    return answer as T;
  };
  return { call, calls };
}

describe('native', () => {
  it('is null outside the desktop app', () => {
    expect(native).toBeNull();
  });

  it('maps each action to the app command and its argument names', async () => {
    const { call, calls } = fakeInvoke({
      pick_folder: '/repo',
      pick_file: '/home/me/.local/bin/claude',
      available_editors: [{ id: 'cursor', label: 'Cursor', available: true }],
      path_exists: true,
      open_in_editor: { success: true },
      reveal_folder: { success: true },
      get_app_settings: { schema: 1, checkUpdatesAtLaunch: true },
      set_app_settings: null,
      check_for_updates: 'up_to_date',
      available_terminals: [{ id: 'terminal', label: 'Terminal', available: true }],
      open_in_terminal: { success: true },
      login_in_terminal: { success: true },
    });
    const api = tauriNative(call);
    expect(await api.openFolderDialog()).toBe('/repo');
    expect(await api.pickFile('Choose the claude file')).toBe('/home/me/.local/bin/claude');
    expect(await api.getAvailableEditors()).toEqual([
      { id: 'cursor', label: 'Cursor', available: true },
    ]);
    expect(await api.pathExists('/repo/wt')).toBe(true);
    expect(await api.openEditorAtPath('/repo/wt', 'vscode', '/repo')).toEqual({ success: true });
    expect(await api.openFolder('/repo/wt')).toEqual({ success: true });
    expect(await api.getAppSettings()).toEqual({ schema: 1, checkUpdatesAtLaunch: true });
    await api.setAppSettings({ schema: 1, checkUpdatesAtLaunch: false });
    expect(await api.checkForUpdates()).toBe('up_to_date');
    expect(await api.getAvailableTerminals()).toEqual([
      { id: 'terminal', label: 'Terminal', available: true },
    ]);
    expect(await api.openInTerminal('/repo/wt')).toEqual({ success: true });
    expect(await api.loginInTerminal('claude', '/repo')).toEqual({ success: true });
    expect(calls).toEqual([
      ['pick_folder', undefined],
      ['pick_file', { title: 'Choose the claude file' }],
      ['available_editors', undefined],
      ['path_exists', { path: '/repo/wt' }],
      ['open_in_editor', { worktreePath: '/repo/wt', editorId: 'vscode' }],
      ['reveal_folder', { worktreePath: '/repo/wt' }],
      ['get_app_settings', undefined],
      ['set_app_settings', { settings: { schema: 1, checkUpdatesAtLaunch: false } }],
      ['check_for_updates', undefined],
      ['available_terminals', undefined],
      ['open_in_terminal', { path: '/repo/wt' }],
      ['login_in_terminal', { provider: 'claude', path: '/repo' }],
    ]);
  });

  it('gives the app a channel for update progress', async () => {
    const { call, calls } = fakeInvoke({ watch_updates: null });
    let deliver: ((m: unknown) => void) | null = null;
    const channel = <T>(onMessage: (m: T) => void) => {
      deliver = onMessage as (m: unknown) => void;
      return 'the-channel';
    };
    const seen: UpdateMessage[] = [];
    await tauriNative(call, channel).watchUpdates((m) => seen.push(m));
    expect(calls).toEqual([['watch_updates', { onEvent: 'the-channel' }]]);
    deliver!({ seq: 3, event: { phase: 'installing', version: '3.1.1' } });
    expect(seen).toEqual([{ seq: 3, event: { phase: 'installing', version: '3.1.1' } }]);
  });

  it('sends the theme as dark or not, with its background for the next launch', async () => {
    const { call, calls } = fakeInvoke({ set_window_theme: null });
    const api = tauriNative(call);
    await api.setWindowTheme('dark', '#0f172a');
    await api.setWindowTheme('light', '#ffffff');
    expect(calls).toEqual([
      ['set_window_theme', { dark: true, background: '#0f172a' }],
      ['set_window_theme', { dark: false, background: '#ffffff' }],
    ]);
  });

  it('turns a refused open into a failed result instead of a rejection', async () => {
    const { call } = fakeInvoke({ open_in_editor: new Error('not allowed') });
    const result = await tauriNative(call).openEditorAtPath('/x', 'cursor');
    expect(result).toEqual({ success: false, error: 'not allowed' });
  });
});

describe('updateCheckMessage', () => {
  it('says what a check found unless the app asked', () => {
    expect(updateCheckMessage('up_to_date')).toBe("You're on the latest version");
    expect(updateCheckMessage('busy')).toBe('Already checking for updates');
    expect(updateCheckMessage('unavailable')).toBe('Updates are checked only in release builds');
    expect(updateCheckMessage('offered')).toBeNull();
  });
});

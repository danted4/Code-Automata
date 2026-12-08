/**
 * Desktop-only actions: the folder and file pickers, finding installed editors, opening a worktree,
 * a terminal running a CLI's login, the app's own settings and update check, and the window's light or dark title bar.
 *
 * In the desktop app these are its own commands (`crates/app/src/native.rs`), which check every
 * path against the projects the server has open. In a plain browser (`yarn dev`, the e2e suite)
 * `native` is null and the UI hides these actions.
 */

import { Channel, invoke } from '@tauri-apps/api/core';
import type { Provider } from '@/lib/api/types/Provider';

export type EditorId = 'cursor' | 'vscode';

export type AvailableEditor = {
  id: EditorId;
  label: string;
  /** False when the editor is known but not installed. */
  available?: boolean;
};

export type OpenEditorResult = { success: boolean; error?: string };

/** A terminal app "Open in terminal" can use (`crates/app/src/terminals.rs`). */
export type TerminalId =
  | 'terminal'
  | 'iterm'
  | 'ghostty'
  | 'warp'
  | 'wezterm'
  | 'kitty'
  | 'windowsTerminal'
  | 'powershell'
  | 'gnome'
  | 'konsole'
  | 'alacritty'
  | 'default';

export type AvailableTerminal = { id: TerminalId; label: string; available: boolean };

/** The app's own settings for this computer (`app-settings.json`). */
export type AppSettings = {
  schema: number;
  checkUpdatesAtLaunch: boolean;
  /** The terminal "Open in terminal" uses; absent picks the first one found. */
  terminal?: TerminalId;
};

/** What "Check for updates" found (a newer version is offered in the app's own dialog). */
export type UpdateCheck = 'up_to_date' | 'offered' | 'busy' | 'unavailable';

/** An accepted update's progress (`UpdateEvent` in `crates/app/src/update.rs`). */
export type UpdateEvent =
  | { phase: 'checking' }
  | { phase: 'idle' }
  | {
      phase: 'downloading';
      version: string;
      downloaded: number;
      total: number | null;
      /** From 1; a failed attempt starts again from zero. */
      attempt: number;
    }
  | { phase: 'installing'; version: string }
  | { phase: 'failed'; version: string }
  | { phase: 'cancelled'; version: string };

/**
 * One update event as the app sends it (`UpdateMessage` in `crates/app/src/update.rs`): numbered
 * from 1 in the order the app recorded them. A newly registered channel first gets the last one
 * again with its number.
 */
export type UpdateMessage = { seq: number; event: UpdateEvent };

export interface NativeApi {
  openFolderDialog: () => Promise<string | null>;
  /** A file picker (an agent's CLI); null when cancelled. */
  pickFile: (title: string) => Promise<string | null>;
  getAvailableEditors: () => Promise<AvailableEditor[]>;
  pathExists: (path: string) => Promise<boolean>;
  openEditorAtPath: (
    worktreePath: string,
    editorId: EditorId,
    projectPath?: string | null
  ) => Promise<OpenEditorResult>;
  openFolder: (worktreePath: string) => Promise<OpenEditorResult>;
  getAvailableTerminals: () => Promise<AvailableTerminal[]>;
  /** A terminal at the folder (a worktree, or a workspace task's folder). */
  openInTerminal: (path: string) => Promise<OpenEditorResult>;
  /**
   * A terminal running the CLI's login (the file the agents run), at the open project's folder; it
   * stays open when the command ends.
   */
  loginInTerminal: (provider: Provider, projectPath: string) => Promise<OpenEditorResult>;
  getAppSettings: () => Promise<AppSettings>;
  setAppSettings: (settings: AppSettings) => Promise<void>;
  checkForUpdates: () => Promise<UpdateCheck>;
  /** Hear about an accepted update's download and install; a later call replaces the listener. */
  watchUpdates: (onMessage: (message: UpdateMessage) => void) => Promise<void>;
  /**
   * The window's title bar and frame drawn light or dark, as the theme is; its background
   * (`#rrggbb`) is kept so the next launch opens in it rather than white.
   */
  setWindowTheme: (scheme: 'light' | 'dark', background: string) => Promise<void>;
}

type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

/** A Tauri channel delivering each message to `onMessage`. */
type MakeChannel = <T>(onMessage: (message: T) => void) => unknown;

const tauriChannel: MakeChannel = <T>(onMessage: (message: T) => void) => {
  const channel = new Channel<T>();
  channel.onmessage = onMessage;
  return channel;
};

/**
 * The API over the app's commands. `call` is Tauri's `invoke` and `channel` makes a Tauri
 * channel, or fakes in tests.
 */
export function tauriNative(call: Invoke, channel: MakeChannel = tauriChannel): NativeApi {
  const open = async (command: string, args: Record<string, unknown>) => {
    try {
      return await call<OpenEditorResult>(command, args);
    } catch (e) {
      return { success: false, error: e instanceof Error ? e.message : String(e) };
    }
  };
  return {
    openFolderDialog: () => call<string | null>('pick_folder'),
    pickFile: (title) => call<string | null>('pick_file', { title }),
    getAvailableEditors: () => call<AvailableEditor[]>('available_editors'),
    pathExists: (path) => call<boolean>('path_exists', { path }),
    // The app checks the folder against every open project, so the project is not sent.
    openEditorAtPath: (worktreePath, editorId) =>
      open('open_in_editor', { worktreePath, editorId }),
    openFolder: (worktreePath) => open('reveal_folder', { worktreePath }),
    getAvailableTerminals: () => call<AvailableTerminal[]>('available_terminals'),
    openInTerminal: (path) => open('open_in_terminal', { path }),
    loginInTerminal: (provider, projectPath) =>
      open('login_in_terminal', { provider, path: projectPath }),
    getAppSettings: () => call<AppSettings>('get_app_settings'),
    setAppSettings: (settings) => call<void>('set_app_settings', { settings }),
    checkForUpdates: () => call<UpdateCheck>('check_for_updates'),
    watchUpdates: (onMessage) => call<void>('watch_updates', { onEvent: channel(onMessage) }),
    setWindowTheme: (scheme, background) =>
      call<void>('set_window_theme', { dark: scheme === 'dark', background }),
  };
}

/** What to tell the user after "Check for updates". Null when the app's dialog said it. */
export function updateCheckMessage(result: UpdateCheck): string | null {
  switch (result) {
    case 'up_to_date':
      return "You're on the latest version";
    case 'busy':
      return 'Already checking for updates';
    case 'unavailable':
      return 'Updates are checked only in release builds';
    case 'offered':
      return null;
  }
}

const inDesktopApp = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const native: NativeApi | null = inDesktopApp ? tauriNative(invoke) : null;

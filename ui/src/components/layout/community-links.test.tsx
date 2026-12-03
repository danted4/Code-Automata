// @vitest-environment jsdom
import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { CommunityLinks, DISCORD_INVITE_URL, GITHUB_ISSUES_URL } from './community-links';

function link(id: string): HTMLAnchorElement {
  const { container } = render(<CommunityLinks />);
  return container.querySelector(`[data-testid="community-${id}"]`) as HTMLAnchorElement;
}

describe('CommunityLinks', () => {
  it('reports issues on GitHub and talks on Discord through the permanent invite', () => {
    expect(GITHUB_ISSUES_URL).toBe('https://github.com/danted4/Code-Automata/issues');
    // An invite works for anyone; a discord.com/channels link only for members.
    expect(DISCORD_INVITE_URL).toMatch(/^https:\/\/discord\.gg\/\w+$/);
    expect(link('github').href).toBe(GITHUB_ISSUES_URL);
    expect(link('discord').href).toBe(DISCORD_INVITE_URL);
  });

  it('opens outside the app and shows the URL in its tooltip', () => {
    for (const [id, url] of [
      ['github', GITHUB_ISSUES_URL],
      ['discord', DISCORD_INVITE_URL],
    ]) {
      const a = link(id);
      expect(a.target).toBe('_blank');
      expect(a.rel).toContain('noopener');
      expect(a.title).toContain(url);
    }
    expect(link('github').title).toMatch(/^Facing an issue\? Report it on GitHub/);
  });

  it('draws each brand mark in the text color beside its name', () => {
    for (const [id, name] of [
      ['github', 'GitHub'],
      ['discord', 'Discord'],
    ]) {
      const a = link(id);
      expect(a.textContent).toBe(name);
      const svg = a.querySelector('svg');
      expect(svg?.getAttribute('fill')).toBe('currentColor');
      expect(svg?.getAttribute('aria-hidden')).toBe('true');
      expect(svg?.querySelector('path')?.getAttribute('d')?.length).toBeGreaterThan(100);
    }
  });
});

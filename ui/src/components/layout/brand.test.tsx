// @vitest-environment jsdom
import { render } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { describe, expect, it } from 'vitest';
import { BrandBar, BrandLockup, OWNER_URL, releaseUrl, TAGLINE } from './brand';

function shown(ui: React.ReactElement) {
  const { container } = render(<MemoryRouter>{ui}</MemoryRouter>);
  const get = (id: string) => container.querySelector(`[data-testid="${id}"]`) as HTMLElement;
  return { container, get };
}

describe('brand', () => {
  it('links the version to its release and the author to their profile', () => {
    expect(releaseUrl('3.3.7')).toBe(
      'https://github.com/danted4/Code-Automata/releases/tag/v3.3.7'
    );
    expect(OWNER_URL).toBe('https://github.com/danted4');
  });

  it('heads the open sidebar with the logo, the name, "v… · by danted4" and the tagline', () => {
    const { container, get } = shown(<BrandLockup version="3.3.7" />);
    expect(container.querySelector('img')?.getAttribute('src')).toBe('/icon.png');
    expect(get('brand-name').textContent).toBe('Code-Automata');
    expect(get('brand-name').getAttribute('href')).toBe('/');
    expect(get('brand-byline').textContent).toBe('v3.3.7 · by danted4');
    expect(container.textContent).toContain(TAGLINE);
  });

  it('opens the version and the author in the browser', () => {
    const { get } = shown(<BrandLockup version="3.3.7" />);
    const version = get('brand-version') as HTMLAnchorElement;
    const owner = get('brand-owner') as HTMLAnchorElement;
    expect(version.href).toBe(releaseUrl('3.3.7'));
    expect(owner.href).toBe(OWNER_URL);
    for (const a of [version, owner]) {
      expect(a.target).toBe('_blank');
      expect(a.rel).toContain('noopener');
    }
  });

  it('shows the same on one line beside the closed rail', () => {
    const { get } = shown(<BrandBar left={56} version="3.3.7" />);
    const bar = get('brand-bar');
    expect(bar.style.left).toBe('72px');
    expect(bar.textContent).toBe(`Code-Automatav3.3.7 · by danted4 · ${TAGLINE}`);
    expect(bar.className).not.toContain('sidebar-appear-late');
  });

  it('fades in late only after the user closed the sidebar', () => {
    const { get } = shown(<BrandBar left={56} appear version="3.3.7" />);
    expect(get('brand-bar').className).toContain('sidebar-appear-late');
  });
});

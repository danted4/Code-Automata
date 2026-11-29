// @vitest-environment jsdom
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { CliPathChooser } from './cli-path-chooser';

const mocks = vi.hoisted(() => ({ choose: vi.fn() }));

vi.mock('@/lib/api', async (importActual) => {
  const actual = await importActual<typeof import('@/lib/api')>();
  return { ...actual, api: { ...actual.api, cliPaths: { ...actual.api.cliPaths, ...mocks } } };
});

const other = { path: '/u/.nvm/versions/node/v22.19.0/bin/codex', version: 'v22.19.0' };

describe('CliPathChooser', () => {
  it('offers a copy under another node version and chooses it only on "Use it"', async () => {
    const info = { provider: 'codex', label: 'Codex' } as ProviderInfo;
    mocks.choose.mockResolvedValue(info);
    const onChosen = vi.fn();
    render(
      <CliPathChooser
        provider="codex"
        label="Codex"
        chosen={null}
        otherNode={other}
        onChosen={onChosen}
      />
    );
    const offer = screen.getByTestId('cli-other-node-codex');
    expect(offer.textContent).toContain('Found in Node v22.19.0, not your current one');
    expect(offer.textContent).toContain(other.path);
    expect(mocks.choose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('cli-other-node-use-codex'));
    await waitFor(() => expect(onChosen).toHaveBeenCalledWith(info));
    expect(mocks.choose).toHaveBeenCalledWith('codex', other.path);
  });

  it('shows no offer without one', () => {
    render(<CliPathChooser provider="codex" label="Codex" chosen={null} onChosen={vi.fn()} />);
    expect(screen.queryByTestId('cli-other-node-codex')).toBeNull();
  });
});

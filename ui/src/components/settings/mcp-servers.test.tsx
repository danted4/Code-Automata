// @vitest-environment jsdom
import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { McpServers } from './mcp-servers';

vi.mock('sonner', () => ({ toast: { error: vi.fn() } }));

describe('McpServers', () => {
  it('lists what was left out, with reasons', () => {
    render(
      <McpServers
        rows={[]}
        onChange={() => {}}
        dropped={[
          {
            server: 'git',
            variable: 'SSH_AUTH_SOCK',
            reason: 'SSH_AUTH_SOCK may not be set: it would change how the agent itself runs',
          },
          {
            server: 'bad.name',
            variable: null,
            reason: `MCP server name "bad.name" may only hold letters, digits, '-' and '_'`,
          },
        ]}
      />
    );
    const block = screen.getByTestId('settings-mcp-dropped');
    const text = block.textContent ?? '';
    expect(text).toContain('Server git: variable SSH_AUTH_SOCK was left out.');
    expect(text).toContain('it would change how the agent itself runs');
    expect(text).toContain('Server bad.name was left out.');
    expect(text).toContain('may only hold letters, digits');
    expect(text).toContain('saving the settings removes them');
  });

  it('shows no block when nothing was left out', () => {
    render(<McpServers rows={[]} onChange={() => {}} dropped={[]} />);
    expect(screen.queryByTestId('settings-mcp-dropped')).toBeNull();
  });
});

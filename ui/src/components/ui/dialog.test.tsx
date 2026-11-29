// @vitest-environment jsdom
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { DialogBody } from './dialog';

describe('DialogBody', () => {
  it('keeps its scrollbar in the dialog margin, clear of the content', () => {
    render(<DialogBody className="space-y-4">x</DialogBody>);
    const classes = screen.getByTestId('dialog-body').className.split(' ');
    for (const c of [
      'overflow-y-auto',
      '-mr-4',
      'pr-4',
      '[scrollbar-gutter:stable]',
      'space-y-4',
    ]) {
      expect(classes).toContain(c);
    }
  });

  it('lets a dialog change the right padding', () => {
    render(<DialogBody className="pr-6">x</DialogBody>);
    const classes = screen.getByTestId('dialog-body').className.split(' ');
    expect(classes).toContain('pr-6');
    expect(classes).not.toContain('pr-4');
  });
});

import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { DiffView } from './DiffView';
import { LintPanel } from './LintPanel';
import { I18nProvider } from '../i18n/I18nProvider';

function renderWithI18n(ui: React.ReactElement) {
  return render(<I18nProvider initialLang="en">{ui}</I18nProvider>);
}

describe('DiffView', () => {
  it('renders removed and added lines as text, never as markup', () => {
    const payload = '<img src=x onerror=alert(1)>';
    const { container } = renderWithI18n(
      <DiffView
        lines={[
          { kind: 'same', text: '# Rust CLI' },
          { kind: 'removed', text: payload },
          { kind: 'added', text: 'Use clap 4.' },
        ]}
      />,
    );
    expect(container.querySelector('img')).toBeNull();
    expect(container.querySelector('script')).toBeNull();
    const removed = screen.getByText(payload);
    expect(removed.tagName).toBe('CODE');
    expect(removed.closest('li')).toHaveClass('diff-line', 'diff-line--removed');
    expect(screen.getByText('Use clap 4.').closest('li')).toHaveClass('diff-line--added');
    expect(screen.getByText('# Rust CLI').closest('li')).toHaveClass('diff-line--same');
  });
});

describe('LintPanel', () => {
  it('shows counts and each finding', () => {
    renderWithI18n(
      <LintPanel
        lint={{
          errors: 1,
          warnings: 2,
          tokens: 512,
          findings: [
            { severity: 'error', code: 'name-mismatch', message: 'name must equal the folder' },
            { severity: 'warning', code: 'tokens', message: 'close to the token budget' },
          ],
        }}
      />,
    );
    expect(screen.getByText('1 errors')).toBeVisible();
    expect(screen.getByText('2 warnings')).toBeVisible();
    expect(screen.getByText('512 tokens')).toBeVisible();
    expect(screen.getByText('name must equal the folder')).toBeVisible();
    expect(screen.getByText('close to the token budget')).toBeVisible();
  });

  it('says so when there are no findings', () => {
    renderWithI18n(<LintPanel lint={{ errors: 0, warnings: 0, tokens: 400, findings: [] }} />);
    expect(screen.getByText('No lint findings.')).toBeVisible();
  });
});

import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { ExternalLink } from './ExternalLink';
import { safeUrl } from './safeUrl';

describe('safeUrl', () => {
  it('accepts http and https URLs', () => {
    expect(safeUrl('https://crates.io/crates/clap')).toBe('https://crates.io/crates/clap');
    expect(safeUrl('http://127.0.0.1:8787/x')).toBe('http://127.0.0.1:8787/x');
    expect(safeUrl('HTTPS://Example.com/a?b=1')).toBe('HTTPS://Example.com/a?b=1');
  });

  it('rejects dangerous, relative and unparsable values', () => {
    for (const bad of [
      'javascript:alert(1)',
      'JaVaScRiPt:alert(1)',
      ' javascript:alert(1)',
      'data:text/html,<img src=x onerror=alert(1)>',
      'DATA:text/html,x',
      '//evil.example/x',
      '/relative/path',
      'relative/path',
      'file:///etc/passwd',
      'ftp://example.com/x',
      'vbscript:msgbox(1)',
      '',
      '   ',
      'not a url',
    ]) {
      expect(safeUrl(bad), bad).toBeNull();
    }
    expect(safeUrl(null)).toBeNull();
    expect(safeUrl(undefined)).toBeNull();
  });
});

describe('ExternalLink', () => {
  it('renders a safe URL as a new-tab link without a referrer', () => {
    render(<ExternalLink href="https://crates.io/crates/clap">crates.io</ExternalLink>);
    const link = screen.getByRole('link', { name: 'crates.io' });
    expect(link).toHaveAttribute('href', 'https://crates.io/crates/clap');
    expect(link).toHaveAttribute('target', '_blank');
    expect(link).toHaveAttribute('rel', 'noopener noreferrer');
  });

  it('renders an unsafe URL as plain text and creates no link', () => {
    const { container } = render(<ExternalLink href="javascript:alert(1)">broken</ExternalLink>);
    expect(container.querySelector('a')).toBeNull();
    expect(container.querySelector('script')).toBeNull();
    expect(screen.getByText('broken')).toBeInTheDocument();
  });

  it('renders plain text when the URL is missing', () => {
    render(<ExternalLink href={null}>no source</ExternalLink>);
    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.getByText('no source')).toBeInTheDocument();
  });
});

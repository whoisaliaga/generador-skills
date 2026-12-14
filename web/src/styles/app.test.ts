import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

// Cheap structural guard for the header layout: jsdom cannot lay out flexbox,
// so the rule itself is asserted instead of the rendered geometry.
const css = readFileSync(resolve(process.cwd(), 'src/styles/app.css'), 'utf8');

function rule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const match = new RegExp(`(^|\\n)${escaped}\\s*\\{([^}]*)\\}`, 'm').exec(css);
  return match?.[2] ?? '';
}

function media(maxWidth: number): string {
  const start = css.indexOf(`@media (max-width: ${maxWidth}px)`);
  if (start === -1) return '';
  const end = css.indexOf('\n}', start);
  return css.slice(start, end === -1 ? undefined : end);
}

describe('header layout CSS', () => {
  it('keeps the nav and the language selector on one row until the narrow breakpoint', () => {
    expect(rule('.header')).toMatch(/flex-wrap:\s*nowrap/);
    expect(rule('.nav')).toMatch(/flex:\s*1 1 auto/);
    expect(rule('.lang')).toMatch(/margin-left:\s*auto/);
    expect(rule('.lang')).toMatch(/flex:\s*0 0 auto/);
  });

  it('wraps only on narrow screens', () => {
    const narrow = media(720);
    expect(narrow).toContain('.header');
    expect(narrow).toMatch(/flex-wrap:\s*wrap/);
  });

  it('keeps keyboard focus visible', () => {
    expect(css).toMatch(/:focus-visible\s*\{[^}]*outline:/);
  });
});

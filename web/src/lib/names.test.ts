import { describe, expect, it } from 'vitest';
import { MAX_NAME, isKebabName, slugifyName } from './names';

describe('isKebabName', () => {
  it('accepts lowercase kebab-case names', () => {
    expect(isKebabName('rust-cli')).toBe(true);
    expect(isKebabName('a')).toBe(true);
    expect(isKebabName('skill2-gen')).toBe(true);
  });

  it('rejects anything that is not kebab-case', () => {
    for (const bad of ['Rust-CLI', 'rust cli', '-rust', 'rust-', 'rust--cli', 'rust_cli', 'rust.cli', '', 'á-b']) {
      expect(isKebabName(bad), bad).toBe(false);
    }
  });

  it('rejects names longer than 64 characters', () => {
    expect(isKebabName('a'.repeat(MAX_NAME))).toBe(true);
    expect(isKebabName('a'.repeat(MAX_NAME + 1))).toBe(false);
  });
});

describe('slugifyName', () => {
  it('turns a proposal title into a valid folder name', () => {
    expect(slugifyName('Rust CLI Args!')).toBe('rust-cli-args');
    expect(slugifyName('  Pi  Skill   Authoring ')).toBe('pi-skill-authoring');
    expect(slugifyName('---')).toBe('');
  });

  it('caps the slug at 64 characters without a trailing hyphen', () => {
    const out = slugifyName('x'.repeat(70));
    expect(out.length).toBe(64);
    expect(isKebabName(out)).toBe(true);
  });
});

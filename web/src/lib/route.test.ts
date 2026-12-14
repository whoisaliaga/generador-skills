import { describe, expect, it } from 'vitest';
import { parseRoute, routeHash } from './route';

describe('parseRoute', () => {
  it('maps the documented fragments to pages', () => {
    expect(parseRoute('')).toEqual({ page: 'home' });
    expect(parseRoute('#')).toEqual({ page: 'home' });
    expect(parseRoute('#/')).toEqual({ page: 'home' });
    expect(parseRoute('#/setup')).toEqual({ page: 'setup' });
    expect(parseRoute('#/create')).toEqual({ page: 'create' });
    expect(parseRoute('#/skills')).toEqual({ page: 'skills' });
    expect(parseRoute('#/skills/rust-cli')).toEqual({ page: 'skill', skill: 'rust-cli' });
    expect(parseRoute('#/update/rust-cli')).toEqual({ page: 'update', skill: 'rust-cli' });
    expect(parseRoute('#/suggest/rust-cli')).toEqual({ page: 'suggest', skill: 'rust-cli' });
  });

  it('decodes skill names and falls back to home for unknown routes', () => {
    expect(parseRoute('#/skills/weird%20name')).toEqual({ page: 'skill', skill: 'weird name' });
    expect(parseRoute('#/nope')).toEqual({ page: 'home' });
    expect(parseRoute('#/skills/')).toEqual({ page: 'skills' });
    expect(parseRoute('#/update')).toEqual({ page: 'home' });
  });

  it('builds the fragment for a route target', () => {
    expect(routeHash('skills')).toBe('#/skills');
    expect(routeHash('skill', 'rust-cli')).toBe('#/skills/rust-cli');
  });
});

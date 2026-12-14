export type Route =
  | { page: 'home' }
  | { page: 'setup' }
  | { page: 'create' }
  | { page: 'skills' }
  | { page: 'skill'; skill: string }
  | { page: 'update'; skill: string }
  | { page: 'suggest'; skill: string };

type Page = Route['page'];

function decode(part: string): string | null {
  try {
    return decodeURIComponent(part);
  } catch {
    return null;
  }
}

/** Parse `#/skills/<name>` style fragments. Unknown shapes fall back to home. */
export function parseRoute(hash: string): Route {
  const path = hash.startsWith('#') ? hash.slice(1) : hash;
  const parts = path.split('/').filter((part) => part !== '');
  if (parts.length === 0) return { page: 'home' };
  const [head, tail, ...rest] = parts;
  if (rest.length > 0) return { page: 'home' };
  switch (head) {
    case 'setup':
      return tail ? { page: 'home' } : { page: 'setup' };
    case 'create':
      return tail ? { page: 'home' } : { page: 'create' };
    case 'skills': {
      if (!tail) return { page: 'skills' };
      const skill = decode(tail);
      return skill === null ? { page: 'home' } : { page: 'skill', skill };
    }
    case 'update': {
      if (!tail) return { page: 'home' };
      const skill = decode(tail);
      return skill === null ? { page: 'home' } : { page: 'update', skill };
    }
    case 'suggest': {
      if (!tail) return { page: 'home' };
      const skill = decode(tail);
      return skill === null ? { page: 'home' } : { page: 'suggest', skill };
    }
    default:
      return { page: 'home' };
  }
}

/** The fragment an anchor uses to reach a page. */
export function routeHash(page: Page, skill?: string): string {
  switch (page) {
    case 'home':
      return '#/';
    case 'setup':
      return '#/setup';
    case 'create':
      return '#/create';
    case 'skills':
      return '#/skills';
    case 'skill':
    case 'update':
    case 'suggest':
      return skill === undefined
        ? '#/skills'
        : `#/${page === 'skill' ? 'skills' : page}/${encodeURIComponent(skill)}`;
  }
}

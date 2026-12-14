import { useEffect, useState } from 'react';
import { parseRoute } from '../lib/route';
import type { Route } from '../lib/route';

/** Tiny hash router: no dependency, no history API beyond the fragment. */
export function useHashRoute(): Route {
  const [route, setRoute] = useState<Route>(() => parseRoute(window.location.hash));

  useEffect(() => {
    const onChange = () => setRoute(parseRoute(window.location.hash));
    window.addEventListener('hashchange', onChange);
    onChange();
    return () => window.removeEventListener('hashchange', onChange);
  }, []);

  return route;
}

export function navigate(page: string, skill?: string): void {
  window.location.hash = page.startsWith('#') ? page : `#/${page}${skill ? `/${encodeURIComponent(skill)}` : ''}`;
}

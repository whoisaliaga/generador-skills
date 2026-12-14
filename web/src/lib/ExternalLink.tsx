import type { ReactNode } from 'react';
import { safeUrl } from './safeUrl';

interface Props {
  href: string | null | undefined;
  children: ReactNode;
  className?: string;
}

/**
 * The only way an external URL reaches the DOM. Unsafe values degrade to text,
 * so a hostile link from a registry or search result can never become an href.
 */
export function ExternalLink({ href, children, className }: Props) {
  const safe = safeUrl(href);
  if (!safe) {
    return <span className={className ?? 'external-text'}>{children}</span>;
  }
  return (
    <a className={className ?? 'external-link'} href={safe} target="_blank" rel="noopener noreferrer">
      {children}
    </a>
  );
}

/**
 * Only http: and https: URLs may ever reach an anchor href.
 * Anything else (javascript:, data:, relative, unparsable, protocol-relative)
 * is not a link: the caller renders the text instead.
 */
export function safeUrl(raw: string | null | undefined): string | null {
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (trimmed === '') return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  const protocol = parsed.protocol.toLowerCase();
  if (protocol !== 'http:' && protocol !== 'https:') return null;
  if (parsed.hostname === '') return null;
  return trimmed;
}

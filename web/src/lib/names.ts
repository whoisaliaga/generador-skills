export const MAX_NAME = 64;

/** Frontmatter and folder names are lowercase kebab-case, at most 64 characters. */
export function isKebabName(name: string): boolean {
  return name.length > 0 && name.length <= MAX_NAME && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name);
}

/** Turn an AI proposal title ("Rust CLI Args!") into a valid folder name. */
export function slugifyName(input: string): string {
  const slug = input
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, MAX_NAME)
    .replace(/-+$/g, '');
  return slug;
}

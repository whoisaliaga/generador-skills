#!/usr/bin/env node
// Fails when the built app cannot satisfy the page CSP:
// no inline <script>/<style>, no style= attributes, no third-party assets,
// and no eval/new Function in the shipped JavaScript.
import { readFileSync, readdirSync, statSync, existsSync } from 'node:fs';
import { join, resolve } from 'node:path';

const dist = resolve(process.cwd(), 'dist');
const problems = [];

function walk(dir) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) out.push(...walk(full));
    else out.push(full);
  }
  return out;
}

function sameOrigin(value) {
  const url = value.trim();
  if (url === '') return false;
  if (url.startsWith('//')) return false;
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(url)) return false;
  return true;
}

function attr(tag, name) {
  const match = new RegExp(`\\b${name}\\s*=\\s*("([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i').exec(tag);
  if (!match) return null;
  return (match[2] ?? match[3] ?? match[4] ?? '').trim();
}

if (!existsSync(dist)) {
  console.error('check:csp: dist/ is missing; run `npm run build` first');
  process.exit(1);
}

const html = readFileSync(join(dist, 'index.html'), 'utf8');

for (const match of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/gi)) {
  const tag = `<script${match[1]}>`;
  const body = match[2] ?? '';
  const src = attr(tag, 'src');
  if (src === null && body.trim() !== '') {
    problems.push('inline <script> with content (the CSP forbids inline scripts)');
  }
  if (src !== null && !sameOrigin(src)) {
    problems.push(`<script src="${src}"> is not same-origin`);
  }
}

for (const match of html.matchAll(/<style\b([^>]*)>([\s\S]*?)<\/style>/gi)) {
  problems.push(`inline <style> found (${(match[2] ?? '').length} bytes)`);
}

for (const match of html.matchAll(/<[^>]*?\bstyle\s*=/gi)) {
  problems.push(`style= attribute found: ${match[0].slice(0, 80)}`);
}

for (const match of html.matchAll(/<link\b[^>]*>/gi)) {
  const tag = match[0];
  const href = attr(tag, 'href');
  if (href !== null && !sameOrigin(href)) {
    problems.push(`<link href="${href}"> is not same-origin`);
  }
}

for (const file of walk(dist).filter((path) => path.endsWith('.js'))) {
  const source = readFileSync(file, 'utf8');
  if (source.includes('eval(')) problems.push(`${file} references eval(`);
  if (source.includes('new Function')) problems.push(`${file} references new Function`);
}

if (problems.length > 0) {
  console.error('check:csp: FAILED');
  for (const problem of problems) console.error(`  - ${problem}`);
  process.exit(1);
}

console.log(`check:csp: OK (index.html is same-origin only, no inline script/style/attribute, no eval)`);

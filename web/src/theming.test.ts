// The theming reference (docs/theming.md) is a public interface for custom
// CSS (#81). It must list every variable the theme defines and every class
// the public styles use, so people can rely on it, and name nothing that no
// longer exists.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

const SRC = fileURLToPath(new URL('.', import.meta.url));
const read = (path: string) => readFileSync(join(SRC, path), 'utf8');

const reference = read('../../docs/theming.md');
const tokens = read('styles/tokens.css');
const styles = read('styles/public.css') + read('styles/base.css');

/** Everything the reference writes in backticks, split into names. */
const documented = new Set(
  (reference.match(/`[^`\n]+`/g) ?? []).flatMap((code) => code.match(/[.-]-?[a-z0-9_-]+/g) ?? []),
);

function isDocumented(name: string): boolean {
  // `--space-1` … `--space-8` stands for the whole scale.
  if (/^--space-\d$/.test(name)) return documented.has('--space-1') && documented.has('--space-8');
  // `.ls-button--secondary` may be listed as `--secondary` after the first
  // modifier of its list.
  const modifier = name.match(/\.ls-[a-z0-9-]+?(--[a-z0-9-]+)$/)?.[1];
  return documented.has(name) || (modifier !== undefined && documented.has(modifier));
}

/** Public components, layouts and pages, where classes appear in markup. */
function publicSources(dir = SRC): string {
  return readdirSync(dir)
    .map((name) => {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) {
        return ['admin', 'api', 'i18n'].includes(name) ? '' : publicSources(path);
      }
      return /\.(astro|tsx?)$/.test(name) && !name.includes('.test.')
        ? readFileSync(path, 'utf8')
        : '';
    })
    .join('\n');
}

describe('theming reference', () => {
  it('lists every variable of the theme', () => {
    const variables = [...new Set(tokens.match(/--[a-z0-9-]+(?=\s*:)/g))];
    expect(variables.length).toBeGreaterThan(20);
    expect(variables.filter((v) => !isDocumented(v))).toEqual([]);
  });

  it('lists every class of the public styles', () => {
    const classes = [...new Set(styles.match(/\.ls-[a-z0-9_-]+/g))];
    expect(classes.length).toBeGreaterThan(50);
    expect(classes.filter((c) => !isDocumented(c))).toEqual([]);
  });

  it('names only classes that exist', () => {
    const listed = [...new Set(reference.match(/\.ls-[a-z0-9_-]+/g))].map((c) => c.slice(1));
    const everywhere = styles + publicSources();
    expect(listed.filter((c) => !new RegExp(`\\b${c}(?![a-z0-9_-])`).test(everywhere))).toEqual([]);
  });
});

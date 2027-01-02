import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, globSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { Script } from 'node:vm';

const root = join(import.meta.dirname, '../..');
const out = join(root, 'site-dist');
execFileSync(process.execPath, [join(import.meta.dirname, 'build.mjs')], { stdio: 'pipe' });
const pages = globSync('**/*.html', { cwd: out }).map((name) => [name, readFileSync(join(out, name), 'utf8')]);

test('every local link, script, style and font on the website exists', () => {
  const styles = globSync('**/*.css', { cwd: out }).map((name) => [name, readFileSync(join(out, name), 'utf8')]);
  for (const [name, text] of [...pages, ...styles]) {
    for (const [, target] of text.matchAll(/(?:\s(?:href|src)="|url\()([^"#)?]+)/g)) {
      if (/^(https?:|data:)/.test(target)) continue;
      const file = target.startsWith('/') ? join(out, target) : join(out, dirname(name), target);
      assert.ok(existsSync(file), `${name} points to ${target}, which does not exist`);
    }
  }
});

test('links inside the website point to headings that exist', () => {
  const ids = Object.fromEntries(pages.map(([name, text]) => [name, new Set([...text.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]))]));
  for (const [name, text] of pages) {
    for (const [, target, id] of text.matchAll(/\shref="([^":#]*)#([^"]+)"/g)) {
      const file = target ? join(dirname(name), target) : name;
      assert.ok(ids[file]?.has(id), `${name} points to ${target}#${id}, which does not exist`);
    }
  }
});

test('every page has a title, a description and a link preview', () => {
  for (const [name, text] of pages.filter(([name]) => name !== '404.html')) {
    for (const needed of ['<title>', 'name="description"', 'rel="canonical"', 'property="og:title"', 'property="og:image"']) {
      assert.ok(text.includes(needed), `${name} has no ${needed}`);
    }
  }
});

test('the website loads nothing from other servers', () => {
  for (const [name, text] of pages) {
    assert.doesNotMatch(text, /<(?:script|img|iframe)[^>]+src="https?:|<link rel="(?:stylesheet|preload|preconnect)"[^>]+href="https?:|url\(https?:/, name);
  }
});

test('the website scripts parse', () => {
  for (const name of globSync('**/*.js', { cwd: out })) new Script(readFileSync(join(out, name), 'utf8'), { filename: name });
  for (const [name, text] of pages) for (const [, code] of text.matchAll(/<script>(.*?)<\/script>/gs)) new Script(code, { filename: name });
});

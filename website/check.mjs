import assert from 'node:assert/strict';
import { readFile, stat } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { pages, meta } from './content.mjs';
import { createSearchIndex, searchPages } from './search.mjs';

const root = path.dirname(fileURLToPath(import.meta.url));
const api = JSON.parse(await readFile(path.join(root, 'api-index.json'), 'utf8'));
const ids = new Set(pages.map(page => page.id));
assert.equal(ids.size, pages.length);
const searchIndex = createSearchIndex(pages, api);
for (const term of ['nextEvent', 'Turn nextEvent', '__aenter__']) {
  assert.ok(searchPages(searchIndex, term).length, `API search: ${term}`);
}
assert.ok(searchPages(searchIndex, 'nextEvent').some(item => item.page.id === 'streaming'));
assert.equal(searchPages(searchIndex, 'no-such-sdk-symbol-xyz').length, 0);
let snippets = 0;
for (const page of pages) {
  assert.ok(page.title && page.description && page.sections.length);
  assert.equal(new Set(page.sections.map(section => section.id)).size, page.sections.length);
  for (const section of page.sections) for (const block of section.blocks) {
    if (block.type === 'code') for (const language of meta.languages) {
      assert.ok(block.samples[language]?.trim(), `${page.id}/${language}`);
      snippets++;
    }
    if (block.type === 'table') assert.ok(block.rows.every(row => row.length === block.headers.length), page.id);
  }
}
for (const [language, items] of Object.entries(api)) for (const item of items) {
  assert.ok(ids.has(item.page), `${language}: ${item.class}.${item.name}`);
}
for (const file of ['index.html', 'content.json', 'search.mjs', 'guide.md', 'coverage.json']) {
  assert.ok((await stat(path.join(root, '../docs', file))).isFile(), `Missing generated ${file}`);
}
const guide = await readFile(path.join(root, '../docs/guide.md'), 'utf8');
assert.match(guide, /from acp_py import Agent/);
assert.match(guide, /@jack4a\/acp-ts/);
assert.match(guide, /pip install acp-local-py/);
assert.doesNotMatch(guide, /from acp_rs import Agent/);
console.log(JSON.stringify({ pages: pages.length, snippets, api: Object.fromEntries(Object.entries(api).map(([lang, items]) => [lang, items.length])) }));

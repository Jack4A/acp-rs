import { mkdir, readFile, writeFile, copyFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { pages, meta } from './content.mjs';

const root = path.dirname(fileURLToPath(import.meta.url));
const output = path.resolve(root, '../docs');
const source = file => path.join(root, file);
const target = file => path.join(output, file);
const api = JSON.parse(await readFile(source('api-index.json'), 'utf8'));
await mkdir(output, { recursive: true });
for (const file of ['index.html', 'style.css', 'app.mjs', 'search.mjs', 'favicon.svg']) {
  await copyFile(source(file), target(file));
}
await writeFile(target('content.json'), JSON.stringify({ meta, pages, api }));
const clean = value => String(value).replaceAll('|', '\\|').replaceAll('\n', '<br>');
const lines = [`# acp-rs SDK 完整使用指南`, '', `核心 Rust ${meta.versions.rust} · Python ${meta.versions.python} · Node ${meta.versions.node} · ${meta.date}`, '', '此文档与在线文档网站由同一内容源生成。除完整入口外，代码片段默认位于异步函数内，已有 agent、session、cwd。所有占位端点、模型、路径、图片数据须替换；能力边界见对应章节。', '', '## 目录', '', ...pages.map(page => `- [${page.title}](#${page.id})`)];
for (const page of pages) {
  lines.push('', `<a id="${page.id}"></a>`, `## ${page.title}`, '', page.description);
  for (const section of page.sections) {
    lines.push('', `### ${section.title}`, '');
    for (const block of section.blocks) {
      if (block.type === 'code') {
        for (const [language, label, extension] of [['rust', 'Rust', 'rust'], ['node', 'Node / TypeScript', 'javascript'], ['python', 'Python', 'python']]) {
          const code = block.samples[language];
          const shell = /^# 终端|^# 先在|^# 在你的/.test(code);
          lines.push(`**${block.title} · ${label}**`, '', '```' + (shell ? 'bash' : extension), code, '```', '');
        }
      } else if (block.type === 'shell') {
        lines.push('```bash', block.text, '```', '');
      } else if (block.type === 'table') {
        lines.push(
          '| ' + block.headers.map(clean).join(' | ') + ' |',
          '| ' + block.headers.map(() => '---').join(' | ') + ' |',
          ...block.rows.map(row => '| ' + row.map(clean).join(' | ') + ' |'),
          '',
        );
      } else if (block.type === 'api') {
        for (const language of meta.languages) {
          lines.push(`**${language} API**`, '', '| 对象 | 方法 / 属性 | 示例章节 |', '| --- | --- | --- |', ...api[language].map(item => `| ${clean(item.class)} | ${clean(item.signature)} | [${item.page}](#${item.page}) |`), '');
        }
      } else {
        lines.push(block.type === 'note' ? '> ' + block.text : block.text, '');
      }
    }
  }
}
const guide = lines.join('\n').trimEnd() + '\n';
await Promise.all([
  writeFile(target('guide.md'), guide),
  writeFile(target('sdk-guide.md'), guide),
]);
await writeFile(target('coverage.json'), JSON.stringify({
  versions: meta.versions,
  revision: meta.revision,
  pages: pages.length,
  examples: pages.flatMap(p => p.sections).flatMap(s => s.blocks).filter(b => b.type === 'code').length * 3,
  api: Object.fromEntries(Object.entries(api).map(([lang, items]) => [lang, items.length])),
}, null, 2));
console.log('Built documentation in docs/');

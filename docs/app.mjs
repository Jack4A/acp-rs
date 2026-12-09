import { createSearchIndex, searchPages } from './search.mjs';
const $ = selector => document.querySelector(selector);
const data = await fetch('./content.json').then(response => {
  if (!response.ok) throw new Error('文档内容加载失败');
  return response.json();
}).catch(error => { $('#article').textContent = error.message; throw error; });
const { pages, meta, api } = data;
const labels = { rust: 'Rust', node: 'TypeScript', python: 'Python' };
let language;
try { language = new URLSearchParams(location.search).get('lang') || localStorage.getItem('acp-docs-language'); } catch {}
if (!(language in labels)) language = 'rust';
let currentPage = null, observer, toastTimer;
const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
};
function inline(node, text) {
  const parts = String(text).split(/(`[^`]+`)/g);
  for (const part of parts) node.append(part.startsWith('`') && part.endsWith('`') ? el('code', '', part.slice(1,-1)) : document.createTextNode(part));
  return node;
}
function highlight(text) {
  const fragment = document.createDocumentFragment();
  const tokens = /\/\/[^\n]*|#[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])*'|\b(?:const|let|async|await|use|pub|fn|mut|if|else|while|for|in|return|try|finally|catch|import|from|def|with|as|class|match|Some|None|Ok|Err|True|False|true|false|print|println|raise|except|pass|void|typeof)\b|\b\d[\d_]*(?:\.\d+)?\b/g;
  let index = 0;
  for (const token of text.matchAll(tokens)) {
    fragment.append(document.createTextNode(text.slice(index, token.index)));
    const value = token[0];
    const kind = value.startsWith('//') || value.startsWith('#') ? 'comment' : /^["']/.test(value) ? 'string' : /^\d/.test(value) ? 'number' : 'keyword';
    fragment.append(el('span', 'tok-' + kind, value));
    index = token.index + value.length;
  }
  fragment.append(document.createTextNode(text.slice(index)));
  return fragment;
}
function notify(message) {
  $('#toast').textContent = message; $('#toast').classList.add('visible');
  clearTimeout(toastTimer); toastTimer = setTimeout(() => $('#toast').classList.remove('visible'), 2200);
}
async function copy(text, button) {
  try {
    if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(text);
    else {
      const area = el('textarea', 'sr-only'); area.value = text; document.body.append(area); area.select();
      if (!document.execCommand('copy')) throw new Error('copy');
      area.remove();
    }
    button.textContent = '已复制'; notify('代码已复制');
    setTimeout(() => { if (button.isConnected) button.textContent = '复制'; }, 1800);
  } catch { notify('复制未成功，请选择代码手动复制'); }
}
function codeBlock(block, raw, lang) {
  const node = el('div', 'code-block');
  const head = el('div', 'code-head'); head.append(el('span', 'code-title', block.title));
  const tools = el('div', 'code-tools'); tools.append(el('span', 'code-language', lang));
  const button = el('button', 'copy-button', '复制'); button.setAttribute('aria-label', `复制代码：${block.title}`);
  button.addEventListener('click', () => copy(raw, button)); tools.append(button); head.append(tools);
  const pre = el('pre'); pre.tabIndex = 0; pre.setAttribute('aria-label', block.title);
  const code = el('code'); code.append(highlight(raw)); pre.append(code);
  node.append(head, pre);
  if (block.type !== 'shell') node.append(el('div', 'code-caption', lang === 'Shell' ? '在终端执行 · 请替换示例路径' : block.full ? '完整示例 · 启动真实 Agent 前请准备登录 / Provider' : '独立片段 · 已有 agent / session / cwd，位于异步函数内'));
  return node;
}
function makeTable(headers, rows, className = '') {
  const wrap = el('div', 'table-wrap ' + className), table = el('table');
  const thead = el('thead'), tr = el('tr');
  for (const title of headers) { const th = el('th', '', title); th.scope = 'col'; tr.append(th); }
  thead.append(tr); table.append(thead);
  const tbody = el('tbody');
  for (const cells of rows) {
    const row = el('tr');
    for (const cell of cells) { const td = el('td'); if (cell instanceof Node) td.append(cell); else inline(td, cell); row.append(td); }
    tbody.append(row);
  }
  table.append(tbody); wrap.append(table); return wrap;
}
function blockNode(block) {
  if (block.type === 'code') {
    const raw = block.samples[language], lang = /^# 终端|^# 先在|^# 在你的/.test(raw) ? 'Shell' : labels[language];
    return codeBlock(block, raw, lang);
  }
  if (block.type === 'shell') return codeBlock(block, block.text, 'Shell');
  if (block.type === 'note') {
    const node = el('aside','callout'); node.append(el('span','callout-label','使用边界')); const text = el('div'); inline(text, block.text); node.append(text); return node;
  }
  if (block.type === 'table') return makeTable(block.headers, block.rows);
  if (block.type === 'api') {
    const node = el('div');
    const list = api[language]; node.append(el('p','api-count',`${labels[language]} · ${list.length} 个方法 / 属性，来自源码声明`));
    for (const cls of [...new Set(list.map(item => item.class))]) {
      node.append(el('h3','',cls));
      const rows = list.filter(item => item.class === cls).map(item => {
        const symbol = el('code','',item.signature), link = el('a','', '查看示例'); link.href = '#/' + item.page;
        return [symbol, link];
      });
      node.append(makeTable(['调用 / 属性','用法'],rows,'api-table'));
    }
    return node;
  }
  return inline(el('p','section-text'),block.text);
}
function drawNav() {
  const nav = $('#navigation'); nav.replaceChildren();
  for (const group of [...new Set(pages.map(page => page.group))]) {
    const section = el('section','nav-group'); section.append(el('h2','',group));
    for (const page of pages.filter(page => page.group === group)) {
      const a = el('a','',page.title); a.href = '#/' + page.id;
      if (page.id === currentPage.id) a.setAttribute('aria-current','page');
      a.addEventListener('click', () => closeMenu()); section.append(a);
    }
    nav.append(section);
  }
}
function drawArticle() {
  const article = $('#article'); article.replaceChildren();
  const header = el('header','page-header' + (currentPage.id === 'overview' ? ' overview' : ''));
  header.append(el('div','eyebrow',currentPage.id === 'overview' ? 'BUILD WITH YOUR AGENTS' : currentPage.group));
  header.append(el('h1','',currentPage.title),el('p','page-description',currentPage.description));
  if (currentPage.id === 'overview') {
    const tags = el('div','meta-row'); tags.append(el('span','', 'v' + meta.version),el('span','', '异步 · 原生接口'),el('span','', pages.length + ' 篇指南')); header.append(tags);
    const flow = el('div','concept-flow');
    for (const [name,type,desc] of [['Agent','CONNECT','连接原生 Agent'],['Session','CONTEXT','管理独立上下文'],['Turn','EXECUTE','执行与实时反馈']]) {
      const item = el('div'); item.append(el('i','',type),el('strong','',name),el('small','',desc)); flow.append(item);
    }
    header.append(flow);
    const links = el('div','start-links');
    for (const [id,title,desc] of [['quickstart','运行第一个示例','三种语言，完整入口'],['api','查阅 API','方法、属性与能力边界']]) {
      const a = el('a','',title); a.href = '#/' + id; a.append(el('small','',desc)); links.append(a);
    }
    header.append(links);
  }
  article.append(header);
  const toc = $('#toc'); toc.replaceChildren();
  for (const section of currentPage.sections) {
    const node = el('section'); node.id = section.id;
    const heading = el('h2','',section.title), anchor = el('a','','#'); anchor.href = `#/${currentPage.id}/${section.id}`; anchor.setAttribute('aria-label', `链接到${section.title}`); heading.append(anchor);
    node.append(heading);
    for (const block of section.blocks) node.append(blockNode(block));
    article.append(node);
    const link = el('a','',section.title); link.href = `#/${currentPage.id}/${section.id}`; link.dataset.section = section.id; toc.append(link);
  }
  $('#breadcrumb').replaceChildren(el('span','', '文档'),document.createTextNode('/ ' + currentPage.group));
  document.title = `${currentPage.title} · acp-rs Docs`;
  document.querySelectorAll('[data-language]').forEach(button => button.setAttribute('aria-pressed',String(button.dataset.language === language)));
  const index = pages.indexOf(currentPage), pagination = $('#pagination'); pagination.replaceChildren();
  for (const [page,label] of [[pages[index - 1],'上一篇'],[pages[index + 1],'下一篇']]) {
    if (!page) { pagination.append(el('div')); continue; }
    const a = el('a'); a.href = '#/' + page.id; a.append(el('small','',label),document.createTextNode(page.title)); pagination.append(a);
  }
  observer?.disconnect();
  observer = new IntersectionObserver(entries => {
    for (const entry of entries) if (entry.isIntersecting) {
      document.querySelectorAll('#toc a').forEach(a => a.classList.toggle('active', a.dataset.section === entry.target.id));
    }
  },{rootMargin:'-90px 0px -60% 0px'});
  article.querySelectorAll(':scope > section').forEach(section => observer.observe(section));
}
function route() {
  const [id = 'overview', anchor] = location.hash.replace(/^#\/?/,'').split('/');
  const page = pages.find(page => page.id === id);
  if (!page) { location.replace('#/overview'); return; }
  if (currentPage !== page) { currentPage = page; drawNav(); drawArticle(); window.scrollTo({top:0,behavior:'instant'}); }
  if (anchor) requestAnimationFrame(() => document.getElementById(anchor)?.scrollIntoView());
}
const mobileQuery = matchMedia('(max-width:800px)');
function syncNavAccess() {
  const hidden = mobileQuery.matches && !$('#sidebar').classList.contains('open');
  $('#sidebar').inert = hidden;
  $('#sidebar').setAttribute('aria-hidden',String(hidden));
}
function closeMenu() { $('#sidebar').classList.remove('open'); $('#scrim').hidden = true; $('#menu').setAttribute('aria-expanded','false'); syncNavAccess(); }
$('#menu').addEventListener('click', () => {
  const open = $('#sidebar').classList.toggle('open'); $('#scrim').hidden = !open; $('#menu').setAttribute('aria-expanded',String(open)); syncNavAccess();
});
$('#scrim').addEventListener('click',closeMenu);
mobileQuery.addEventListener('change',closeMenu);
syncNavAccess();
$('.skip').addEventListener('click',event => {event.preventDefault();$('#main').focus();});
$('#theme').setAttribute('aria-label',document.documentElement.dataset.theme === 'dark' ? '切换浅色模式' : '切换深色模式');
$('#theme').addEventListener('click', () => {
  const theme = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
  document.documentElement.dataset.theme = theme;
  $('#theme').setAttribute('aria-label', theme === 'dark' ? '切换浅色模式' : '切换深色模式');
  try { localStorage.setItem('acp-docs-theme',theme); } catch {}
});
document.querySelectorAll('[data-language]').forEach(button => button.addEventListener('click', () => {
  language = button.dataset.language;
  try { localStorage.setItem('acp-docs-language',language); } catch {}
  const url = new URL(location.href); url.searchParams.set('lang',language); history.replaceState(null,'',url);
  const top = window.scrollY; drawArticle(); window.scrollTo({top,behavior:'instant'});
}));
const dialog = $('#search-dialog'), input = $('#search-input');
let results = [], selected = 0;
const searchIndex = createSearchIndex(pages, api);
function drawSearch() {
  results = searchPages(searchIndex, input.value);
  selected = 0;
  const container = $('#search-results'); container.replaceChildren();
  if (!results.length) { container.append(el('div','search-empty',`没有找到“${input.value}”，试试 resume、权限或模型。`)); input.removeAttribute('aria-activedescendant'); return; }
  results.forEach((item,index) => {
    const button = el('button','search-result'); button.id = 'search-result-' + index; button.role = 'option'; button.setAttribute('aria-selected',String(index === 0));
    button.append(el('span','',item.page.group),el('strong','',item.page.title),el('small','',item.page.description));
    button.addEventListener('click', () => openResult(index)); container.append(button);
  });
  input.setAttribute('aria-activedescendant','search-result-0');
}
function openResult(index) { if (!results[index]) return; const target = results[index].page.id; dialog.close(); location.hash = '#/' + target; closeMenu(); }
function openSearch() { closeMenu(); if (!dialog.open) dialog.showModal(); input.value = ''; drawSearch(); input.focus(); }
$('#search-open').addEventListener('click',openSearch); $('#search-close').addEventListener('click', () => dialog.close()); input.addEventListener('input',drawSearch);
dialog.addEventListener('click', event => { if (event.target === dialog && (event.clientX < dialog.getBoundingClientRect().left || event.clientX > dialog.getBoundingClientRect().right || event.clientY < dialog.getBoundingClientRect().top || event.clientY > dialog.getBoundingClientRect().bottom)) dialog.close(); });
input.addEventListener('keydown',event => {
  if (event.key === 'Enter') { event.preventDefault(); openResult(selected); }
  if (['ArrowDown','ArrowUp'].includes(event.key) && results.length) {
    event.preventDefault(); selected = (selected + (event.key === 'ArrowDown' ? 1 : -1) + results.length) % results.length;
    document.querySelectorAll('.search-result').forEach((button,index) => button.setAttribute('aria-selected',String(selected === index)));
    const id = 'search-result-' + selected; input.setAttribute('aria-activedescendant',id); document.getElementById(id).scrollIntoView({block:'nearest'});
  }
});
document.addEventListener('keydown', event => {
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') { event.preventDefault(); openSearch(); }
  if (event.key === '/' && !/input|textarea/i.test(document.activeElement.tagName) && !dialog.open) { event.preventDefault(); openSearch(); }
  if (event.key === 'Escape') closeMenu();
});
window.addEventListener('hashchange',route); route();

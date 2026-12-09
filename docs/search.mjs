// Index both prose/examples and API declarations, including methods without a
// literal occurrence in an example (such as TypeScript's nextEvent).
export function createSearchIndex(pages, api) {
  const declarations = Object.entries(api).flatMap(([language, items]) =>
    items.map(item => ({ ...item, text: `${language} ${item.class}.${item.name} ${item.signature}` })));
  return pages.map(page => ({
    page,
    title: page.title.toLowerCase(),
    text: (JSON.stringify(page) + '\n' + declarations
      .filter(item => page.id === 'api' || item.page === page.id)
      .map(item => item.text).join('\n')).toLowerCase(),
  }));
}

export function searchPages(index, query, limit = 10) {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  return index.filter(item => words.every(word => item.text.includes(word)))
    .map(item => ({ ...item, score: words.reduce((score, word) => score +
      (item.title.includes(word) ? 20 : item.page.id.includes(word) ? 18 :
        item.page.description.toLowerCase().includes(word) ? 10 : 1), 0) }))
    .sort((a, b) => b.score - a.score).slice(0, limit);
}

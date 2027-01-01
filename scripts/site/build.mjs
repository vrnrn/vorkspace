// Puts the website together in site-dist/, ready to upload. It only adds what depends on the
// address: each page's own link, the picture shown when somebody shares it, and the sitemap.
import { cpSync, globSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';

export const ADDRESS = 'https://vorkspace.vrnrn.com';
const root = join(import.meta.dirname, '../..');
const out = join(root, 'site-dist');
// share-card.html is only what share.png is drawn from
const skipped = new Set(['share-card.html', '.DS_Store']);

rmSync(out, { recursive: true, force: true });
cpSync(join(root, 'site'), out, { recursive: true, filter: (file) => !skipped.has(basename(file)) });

// The branding page hands out the same files the brand guide in docs/branding describes
const brand = {
  Logos: ['Wordmark.svg', 'Wordmark-Graphite.svg', 'Wordmark-2760.png', 'Mark.svg', 'Mark-Graphite.svg', 'Mark-2048.png'],
  macOS: ['AppIcon.svg', 'AppIcon.png'],
  Avatar: ['Avatar.png'],
  Banners: ['Cover.png', 'Social.png', 'Readme.png'],
  '.': ['Guide.pdf'],
};
for (const [folder, files] of Object.entries(brand)) {
  for (const file of files) cpSync(join(root, 'docs/branding', folder, file), join(out, 'brand', file));
}

const pages = [];
for (const name of globSync('**/*.html', { cwd: out }).sort()) {
  let page = readFileSync(join(out, name), 'utf8').replace(/<!--.*?-->\n?/gs, '');
  if (name !== '404.html') {
    const url = `${ADDRESS}/${name.replace(/(index)?\.html$/, '')}`;
    pages.push(url);
    page = page.replace('<link rel="icon"', `<link rel="canonical" href="${url}"><meta property="og:url" content="${url}">
<meta property="og:image" content="${ADDRESS}/share.png"><meta property="og:image:width" content="1200"><meta property="og:image:height" content="630"><meta property="og:image:alt" content="Two large black eyes on an off-white page, above the words: Tell me what you want."><meta name="twitter:card" content="summary_large_image">
<link rel="icon"`);
  }
  writeFileSync(join(out, name), page);
}
writeFileSync(join(out, 'sitemap.xml'), `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">${pages.map((url) => `<url><loc>${url}</loc></url>`).join('')}</urlset>
`);
console.log(`Built ${pages.length} pages in ${out}`);

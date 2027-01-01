#!/usr/bin/env python3
"""Rewrites the parts every page in site/docs shares, and its search index.

To change a page, edit the text inside its <article> and run: npm run site:build
To add a page, list it in NAV, create a file with <title>, a description and an <article>, and run this.
The pages themselves are plain HTML and need no build step."""
import html,os,re
HERE=os.path.dirname(os.path.abspath(__file__))+'/../../site/docs/'
NAV=[('Start here',['index.html','download.html','getting-started.html']),
('Use Vorkspace',['chief-and-bots.html','tasks-and-home.html','sessions.html','files-and-search.html']),
('Set it up',['clis.html','folders-and-permissions.html']),
('Look it up',['shortcuts.html','data-and-privacy.html','troubleshooting.html'])]
ORDER=[p for _,l in NAV for p in l]
REPO='https://github.com/vrnrn/vorkspace'
text=lambda s:re.sub(r'\s+',' ',html.unescape(re.sub(r'<[^>]+>',' ',s))).replace(' .','.').replace(' ,',',').strip()
slug=lambda s:re.sub(r'[^a-z0-9]+','-',text(s).lower().replace('’','')).strip('-')
SEARCH='<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="7" cy="7" r="4.700"/><path d="M10.600 10.600L14 14"/></svg>'
import json
current=' aria-current="page"'
pages={}
for p in ORDER:
    s=open(HERE+p).read();art=re.search(r'<article>\n?(.*?)\n?</article>',s,re.S).group(1)
    art=re.sub(r'<a class="anchor".*?</a>','',art,flags=re.S);seen=set()
    def head(m):
        tag,attrs,body=m.groups();i=re.search(r'id="([^"]+)"',attrs);i=i.group(1) if i else slug(body)
        assert i not in seen,(p,i);seen.add(i)
        return f'<{tag} id="{i}">{body}<a class="anchor" href="#{i}" aria-label="Link to “{html.escape(text(body))}”">#</a></{tag}>'
    art=re.sub(r'<(h[23])([^>]*)>(.*?)</\1>',head,art,flags=re.S)
    pages[p]={'art':art,'title':text(re.search(r'<h1[^>]*>(.*?)</h1>',art,re.S).group(1)),'desc':re.search(r'name="description" content="([^"]*)"',s).group(1)}
label=lambda p:'Overview' if p=='index.html' else pages[p]['title']
index=[]
for n,p in enumerate(ORDER):
    d=pages[p];art=d['art'];plain=re.sub(r'<a class="anchor".*?</a>','',art,flags=re.S)
    parts=re.split(r'<h([23]) id="([^"]+)">(.*?)</h\1>',plain,flags=re.S)
    index.append({'p':label(p),'h':label(p),'u':p,'t':text(re.sub(r'<h1.*?</h1>','',parts[0],flags=re.S))})
    for k in range(1,len(parts),4):index.append({'p':label(p),'h':text(parts[k+2]),'u':p+'#'+parts[k+1],'t':text(parts[k+3])})
    nav=''.join(f'<h2>{g}</h2><ul>'+''.join(f'<li><a href="{q}"{current if q==p else ""}>{label(q)}</a></li>' for q in l)+'</ul>' for g,l in NAV)
    hs=re.findall(r'<h2 id="([^"]+)">(.*?)<a class="anchor"',art,re.S)
    toc='<nav class="toc" aria-label="On this page"><strong>On this page</strong><ul>'+''.join(f'<li><a href="#{i}">{text(t)}</a></li>' for i,t in hs)+'</ul></nav>' if len(hs)>1 else '<div class="toc"></div>'
    pn=''
    if n:pn+=f'<a href="{ORDER[n-1]}" rel="prev"><span>Previous</span>{label(ORDER[n-1])}</a>'
    if n<len(ORDER)-1:pn+=f'<a class="next" href="{ORDER[n+1]}" rel="next"><span>Next</span>{label(ORDER[n+1])}</a>'
    title='Vorkspace docs' if p=='index.html' else d['title']+' · Vorkspace docs'
    open(HERE+p,'w').write(f'''<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<meta name="description" content="{d['desc']}">
<meta property="og:title" content="{title}"><meta property="og:description" content="{d['desc']}"><meta property="og:type" content="article"><meta property="og:site_name" content="Vorkspace">
<link rel="icon" href="../favicon.svg" type="image/svg+xml">
<link rel="preload" href="../fonts/Gabarito.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="../kit.css">
<link rel="stylesheet" href="docs.css">
<script>document.documentElement.className='js'</script>
</head>
<body>
<a class="skip" href="#main">Skip to the page</a>
<header class="top"><a class="logo" href="../index.html" aria-label="Vorkspace home">Vorkspace</a><a class="here" href="index.html">Docs</a><button class="find js-only" type="button" aria-label="Search docs">{SEARCH}<span>Search docs</span><kbd>/</kbd></button><a href="{REPO}">GitHub</a></header>
<div class="frame">
<button class="menu" type="button" aria-expanded="false" aria-controls="nav">Menu<em>{label(p)}</em><svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.500 5L7 9.500 11.500 5"/></svg></button>
<nav class="side" id="nav" aria-label="Docs pages">{nav}</nav>
<div class="sheet">
<main id="main" tabindex="-1">
<article>
{art}
</article>
<nav class="pn" aria-label="Previous and next page">{pn}</nav>
<p class="foot">Names, messages and files in the pictures are made up. Something wrong on this page? <a href="{REPO}/issues">Open an issue on GitHub</a>.</p>
</main>
{toc}
</div>
</div>
<dialog aria-label="Search docs"><div class="qbar">{SEARCH}<input type="search" placeholder="Search docs" aria-label="Search docs" role="combobox" aria-expanded="true" aria-controls="hits" autocomplete="off" spellcheck="false"><button type="button">Close</button></div><p id="said" role="status"></p><ul id="hits" role="listbox" aria-label="Results"></ul></dialog>
<script src="../kit.js"></script>
<script src="search-index.js"></script>
<script src="docs.js"></script>
</body>
</html>
''')
open(HERE+'search-index.js','w').write('// Written by refresh.py\nconst DOCS_INDEX='+json.dumps(index,ensure_ascii=False,separators=(',',':'))+';\n')
print(len(pages),'pages,',len(index),'search entries')

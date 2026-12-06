// The embed (#107): shows the newest albums as tiles on another website.
// Served as /embed.js, a classic script, with the count texts put in place
// of the placeholder below (lib/embed.ts). Usage:
//
//   <div data-leafshutter-albums data-limit="6"></div>
//   <script src="https://photos.example.com/embed.js" async></script>
//
// It reads the JSON feed from the instance it was loaded from, so the
// website must be listed under Settings → Site. Everything is built with
// DOM methods, never from HTML strings, inside a shadow root, so neither
// the albums' texts nor the host page's styles can affect the other.
/* global LEAFSHUTTER_TEXTS */
(function () {
  'use strict';
  /** @type {Record<string, Record<string, string>>} */
  const TEXTS = LEAFSHUTTER_TEXTS;
  const script = document.currentScript;
  if (!script || !('src' in script) || !script.src) return;
  const instance = new URL(script.src).origin;

  const STYLE = [
    ':host{display:block}',
    '.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(var(--ls-embed-tile-width,220px),1fr));gap:var(--ls-embed-gap,16px);margin:0;padding:0;list-style:none}',
    'a{display:block;color:inherit;text-decoration:none}',
    '.cover{display:block;aspect-ratio:var(--ls-embed-aspect-ratio,1);overflow:hidden;border-radius:var(--ls-embed-radius,4px);background:var(--ls-embed-placeholder,rgba(127,127,127,.18))}',
    '.cover img{display:block;width:100%;height:100%;object-fit:cover;transition:transform .3s ease}',
    'a:hover .cover img{transform:scale(1.03)}',
    'a:focus-visible{outline:2px solid currentColor;outline-offset:3px}',
    '.title{display:block;margin-top:.5em;font-weight:600;line-height:1.3}',
    '.meta{display:block;margin-top:.15em;font-size:.85em;opacity:.7}',
    '@media (prefers-reduced-motion:reduce){.cover img{transition:none}a:hover .cover img{transform:none}}',
  ].join('');

  /** A URL from the feed, absolute, and only on the web. */
  function safeUrl(value) {
    try {
      const url = new URL(value, instance);
      return url.protocol === 'https:' || url.protocol === 'http:' ? url.href : null;
    } catch {
      return null;
    }
  }

  function language(element) {
    const tags = [
      element.getAttribute('data-lang'),
      document.documentElement.lang,
      navigator.language,
    ];
    for (let i = 0; i < tags.length; i++) {
      const base = (tags[i] || '').toLowerCase().split('-')[0];
      if (TEXTS[base]) return base;
    }
    return 'en';
  }

  function count(lang, kind, n) {
    const form = new Intl.PluralRules(lang).select(n) === 'one' ? 'one' : 'other';
    return TEXTS[lang][kind + '.' + form].replace('{count}', new Intl.NumberFormat(lang).format(n));
  }

  function meta(lang, album) {
    const parts = [];
    const date = new Date(album.date + 'T00:00:00Z');
    if (!isNaN(date.getTime())) {
      parts.push(
        new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeZone: 'UTC' }).format(date),
      );
    }
    if (album.photo_count > 0) parts.push(count(lang, 'photos', album.photo_count));
    if (album.video_count > 0) parts.push(count(lang, 'videos', album.video_count));
    return parts.join(' · ');
  }

  function picture(cover) {
    const element = document.createElement('picture');
    const formats = ['avif', 'webp', 'jpeg'];
    for (let f = 0; f < formats.length; f++) {
      const srcset = (cover.sources || [])
        .filter(function (s) {
          return s.format === formats[f] && safeUrl(s.url);
        })
        .map(function (s) {
          return safeUrl(s.url) + ' ' + s.width + 'w';
        })
        .join(', ');
      if (!srcset) continue;
      const source = document.createElement('source');
      source.type = 'image/' + formats[f];
      source.srcset = srcset;
      source.sizes = '(min-width: 600px) 300px, 50vw';
      element.appendChild(source);
    }
    const img = document.createElement('img');
    img.src = safeUrl(cover.url) || '';
    img.width = cover.width;
    img.height = cover.height;
    img.alt = '';
    img.loading = 'lazy';
    img.decoding = 'async';
    element.appendChild(img);
    return element;
  }

  function tile(lang, album) {
    const href = safeUrl(album.url);
    if (!href) return null;
    const item = document.createElement('li');
    const link = document.createElement('a');
    link.href = href;
    const cover = document.createElement('span');
    cover.className = 'cover';
    if (album.cover && safeUrl(album.cover.url)) cover.appendChild(picture(album.cover));
    const title = document.createElement('span');
    title.className = 'title';
    title.textContent = album.title;
    const line = document.createElement('span');
    line.className = 'meta';
    line.textContent = meta(lang, album);
    link.append(cover, title, line);
    item.appendChild(link);
    return item;
  }

  function render(element) {
    if (element.shadowRoot || element.hasAttribute('data-leafshutter-done')) return;
    element.setAttribute('data-leafshutter-done', '');
    const query = new URLSearchParams();
    const limit = element.getAttribute('data-limit');
    if (limit) query.set('limit', limit);
    const category = element.getAttribute('data-category');
    if (category) query.set('category', category);
    const url = instance + '/api/v1/feeds/albums' + (query.size ? '?' + query : '');
    fetch(url, { credentials: 'omit' })
      .then(function (response) {
        if (!response.ok) throw new Error('the feed answered ' + response.status);
        return response.json();
      })
      .then(function (feed) {
        const lang = language(element);
        const root = element.attachShadow({ mode: 'open' });
        const style = document.createElement('style');
        style.textContent = STYLE;
        const list = document.createElement('ul');
        list.className = 'grid';
        list.setAttribute('part', 'grid');
        (feed.albums || []).forEach(function (album) {
          const item = tile(lang, album);
          if (item) list.appendChild(item);
        });
        root.append(style, list);
      })
      .catch(function (error) {
        console.warn(
          'Leafshutter: cannot show the albums from ' +
            instance +
            ' (' +
            (error && error.message) +
            '). Is this website (' +
            location.origin +
            ') listed under Settings → Site → Show albums on other websites?',
        );
      });
  }

  function start() {
    document.querySelectorAll('[data-leafshutter-albums]').forEach(render);
  }
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', start);
  } else {
    start();
  }
})();

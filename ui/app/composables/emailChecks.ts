import type { Detail } from './useMailbox'

export type Level = 'error' | 'warn' | 'info' | 'ok'

export interface Finding {
  level: Level
  title: string
  detail?: string
  link?: string
}

/** Gmail clips messages whose HTML is larger than about 102 KB. */
export const GMAIL_CLIP_BYTES = 102 * 1024

interface Feature {
  name: string
  /** Clients where it is unsupported or only partly supported. */
  clients: string
  level: Level
  search: string
  css?: RegExp
  html?: string
  /** Replaces the generic "not supported in …" sentence. */
  detail?: string
}

/**
 * A curated subset of well-known gaps, not the full caniemail.com dataset.
 * Every finding links to caniemail for the complete, current picture.
 */
const FEATURES: Feature[] = [
  { name: 'Flexbox (display: flex)', clients: 'Outlook for Windows', level: 'warn', search: 'flex', css: /display\s*:\s*(inline-)?flex/ },
  { name: 'CSS Grid', clients: 'Gmail, Outlook for Windows', level: 'warn', search: 'grid', css: /display\s*:\s*(inline-)?grid/ },
  { name: 'CSS position', clients: 'Gmail, Outlook for Windows', level: 'warn', search: 'position', css: /position\s*:\s*(absolute|fixed|sticky|relative)/ },
  { name: 'CSS custom properties (var())', clients: 'Gmail, Outlook for Windows', level: 'warn', search: 'variables', css: /var\(\s*--/ },
  { name: 'Web fonts (@font-face)', clients: 'Gmail, Outlook for Windows', level: 'info', search: 'font-face', css: /@font-face/ },
  { name: 'CSS background images', clients: 'Outlook for Windows (needs VML)', level: 'warn', search: 'background-image', css: /background(-image)?\s*:[^;]*url\(/ },
  { name: 'border-radius', clients: 'Outlook for Windows', level: 'info', search: 'border-radius', css: /border(-[a-z]+)*-radius\s*:/ },
  { name: 'max-width / min-width', clients: 'Outlook for Windows', level: 'info', search: 'max-width', css: /(max|min)-width\s*:/ },
  { name: 'box-shadow', clients: 'Outlook for Windows', level: 'info', search: 'box-shadow', css: /box-shadow\s*:/ },
  { name: 'calc()', clients: 'Outlook for Windows', level: 'info', search: 'calc', css: /calc\(/ },
  { name: 'Media queries', clients: 'Outlook for Windows', level: 'info', search: 'media', css: /@media/ },
  { name: 'Dark mode styles (prefers-color-scheme)', clients: 'Gmail, Outlook for Windows', level: 'info', search: 'prefers-color-scheme', css: /prefers-color-scheme/ },
  { name: 'CSS animations', clients: 'Gmail, Outlook', level: 'info', search: 'animation', css: /@keyframes|animation\s*:/ },
  { name: ':hover styles', clients: 'Outlook for Windows, some mobile apps', level: 'info', search: 'hover', css: /:hover/ },
  { name: 'Inline <svg>', clients: 'Gmail, Outlook for Windows', level: 'warn', search: 'svg', html: 'svg' },
  { name: 'SVG images', clients: 'Gmail, Outlook for Windows', level: 'warn', search: 'svg', html: 'img[src$=".svg" i]' },
  { name: '<video> / <audio>', clients: 'most clients except Apple Mail', level: 'warn', search: 'video', html: 'video, audio' },
  { name: 'Forms', clients: 'Gmail, Outlook and most webmail', level: 'warn', search: 'form', html: 'form, input, select, textarea' },
  { name: 'External stylesheets (<link rel=stylesheet>)', clients: 'Gmail, Outlook', level: 'error', search: 'link', html: 'link[rel~="stylesheet" i]' },
  { name: 'JavaScript', clients: '', detail: 'Email clients remove scripts; nothing in <script> will run.', level: 'error', search: 'script', html: 'script' },
]

const n = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`

function header(d: Detail, name: string) {
  return d.headers.find(h => h.name.toLowerCase() === name.toLowerCase())?.value
}

export function basicChecks(d: Detail, html: string | null, doc: Document | null): Finding[] {
  const out: Finding[] = []
  const subject = d.subject?.trim() ?? ''

  if (!subject) out.push({ level: 'error', title: 'Missing subject' })
  else if (subject.length > 70) out.push({ level: 'warn', title: `Long subject (${subject.length} characters)`, detail: 'Inbox lists usually show 40–70 characters.' })
  else out.push({ level: 'ok', title: `Subject length is fine (${subject.length} characters)` })

  if (!d.from.length) out.push({ level: 'error', title: 'Missing From header' })
  if (!header(d, 'Message-ID')) out.push({ level: 'warn', title: 'Missing Message-ID header', detail: 'Some providers treat messages without one as spam.' })
  if (!header(d, 'Date')) out.push({ level: 'warn', title: 'Missing Date header' })

  if (d.has_html && !d.has_text) {
    out.push({ level: 'warn', title: 'No plain-text part', detail: 'Add a text/plain alternative for accessibility, text-only clients and spam filters.' })
  }
  else if (d.has_html) {
    out.push({ level: 'ok', title: 'Has both HTML and plain-text parts' })
  }

  const unsub = header(d, 'List-Unsubscribe')
  if (!unsub) {
    out.push({ level: 'warn', title: 'No List-Unsubscribe header', detail: 'Gmail and Yahoo require one-click unsubscribe for bulk senders. Ignore this for transactional mail.' })
  }
  else if (!header(d, 'List-Unsubscribe-Post')) {
    out.push({ level: 'info', title: 'List-Unsubscribe without List-Unsubscribe-Post', detail: 'Add "List-Unsubscribe-Post: List-Unsubscribe=One-Click" for one-click unsubscribe (RFC 8058).' })
  }
  else {
    out.push({ level: 'ok', title: 'One-click unsubscribe headers present' })
  }

  if (html !== null) {
    const bytes = new Blob([html]).size
    const kb = (bytes / 1024).toFixed(1)
    if (bytes > GMAIL_CLIP_BYTES) out.push({ level: 'error', title: `HTML is ${kb} KB, so Gmail will clip it`, detail: 'Gmail hides everything after ~102 KB behind "View entire message".' })
    else if (bytes > GMAIL_CLIP_BYTES * 0.8) out.push({ level: 'warn', title: `HTML is ${kb} KB, close to Gmail's ~102 KB clipping limit` })
    else out.push({ level: 'ok', title: `HTML size ${kb} KB is under Gmail's clipping limit` })
  }

  if (doc) {
    const imgs = [...doc.querySelectorAll('img')]
    const noAlt = imgs.filter(i => !i.hasAttribute('alt'))
    if (noAlt.length) out.push({ level: 'warn', title: `${noAlt.length} of ${n(imgs.length, 'image has', 'images have')} no alt attribute`, detail: 'Use alt="" for decorative images so screen readers skip them.' })
    else if (imgs.length) out.push({ level: 'ok', title: imgs.length === 1 ? 'The image has an alt attribute' : `All ${imgs.length} images have alt attributes` })

    const anchors = [...doc.querySelectorAll('a')]
    const empty = anchors.filter((a) => {
      const href = a.getAttribute('href')?.trim() ?? ''
      return !href || href === '#'
    })
    if (empty.length) out.push({ level: 'warn', title: `${n(empty.length, 'link has', 'links have')} an empty or "#" href` })
    const insecure = anchors.filter(a => /^http:\/\//i.test(a.getAttribute('href') ?? ''))
    if (insecure.length) out.push({ level: 'info', title: `${n(insecure.length, 'link uses', 'links use')} http:// instead of https://` })
    if (!doc.documentElement.getAttribute('lang') && /<html/i.test(html ?? '')) {
      out.push({ level: 'info', title: 'No lang attribute on <html>', detail: 'Screen readers use it to pick the right pronunciation.' })
    }
  }

  return out
}

export function compatibilityChecks(html: string, doc: Document): Finding[] {
  const css = [
    ...[...doc.querySelectorAll('style')].map(s => s.textContent ?? ''),
    ...[...doc.querySelectorAll('[style]')].map(e => e.getAttribute('style') ?? ''),
  ].join('\n').toLowerCase()

  const out: Finding[] = []
  for (const f of FEATURES) {
    const hit = (f.css && f.css.test(css)) || (f.html && doc.querySelector(f.html))
    if (hit) {
      out.push({
        level: f.level,
        title: f.name,
        detail: f.detail ?? `Not supported, or only partly, in ${f.clients}.`,
        link: `https://www.caniemail.com/search/?s=${encodeURIComponent(f.search)}`,
      })
    }
  }
  if (!out.length && html) out.push({ level: 'ok', title: 'No commonly unsupported features found' })
  return out
}

export function parseHtml(html: string): Document {
  // DOMParser builds an inert document: scripts don't run, resources don't load.
  return new DOMParser().parseFromString(html, 'text/html')
}

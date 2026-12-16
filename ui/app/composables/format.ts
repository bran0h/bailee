import type { Mailbox } from './useMailbox'

export function displayName(m?: Mailbox | null, fallback = '') {
  return m?.name || m?.address || fallback
}

export function formatAddress(m: Mailbox) {
  return m.name && m.address ? `${m.name} <${m.address}>` : (m.address || m.name || '')
}

export function initials(s: string) {
  const parts = s.replace(/[<>@.].*$/, '').split(/[\s_-]+/).filter(Boolean)
  return ((parts[0]?.[0] ?? '?') + (parts[1]?.[0] ?? '')).toUpperCase()
}

export function hue(s: string) {
  let h = 0
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0
  return h % 360
}

export function formatSize(n: number) {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / 1024 / 1024).toFixed(1)} MB`
}

const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' })

export function shortTime(iso: string, now = Date.now()) {
  const d = new Date(iso)
  const diff = (now - d.getTime()) / 1000
  if (diff < 45) return 'now'
  if (diff < 3600) return rtf.format(-Math.round(diff / 60), 'minute')
  const today = new Date(now).toDateString() === d.toDateString()
  if (today) return d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  return d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
}

export function longTime(iso: string) {
  return new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'medium' })
}

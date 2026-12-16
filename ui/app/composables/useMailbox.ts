export interface Mailbox {
  name: string | null
  address: string | null
}

export interface Summary {
  id: string
  received_at: string
  envelope_from: string
  envelope_to: string[]
  helo: string
  project: string | null
  subject: string | null
  from: Mailbox[]
  to: Mailbox[]
  cc: Mailbox[]
  date: string | null
  snippet: string
  size: number
  attachments: number
  has_html: boolean
  has_text: boolean
  read: boolean
}

export interface Attachment {
  index: number
  filename: string | null
  content_type: string
  size: number
  content_id: string | null
  inline: boolean
  is_message: boolean
}

export type Detail = Omit<Summary, 'attachments'> & {
  headers: { name: string, value: string }[]
  text: string | null
  attachments: Attachment[]
}

export interface Info {
  name: string
  version: string
  smtp: string
  messages: number
  max_messages: number
  persistent: boolean
  relays: Relay[]
}

export interface Relay {
  name: string
  host: string
  port: number | null
  email: string | null
}

export interface MailboxCount {
  name: string
  total: number
  unread: number
}

export interface Scope {
  to?: string
  project?: string
}

type ServerEvent =
  | { type: 'created', message: Summary }
  | { type: 'updated', message: Summary }
  | { type: 'deleted', ids: string[] }
  | { type: 'cleared' }
  | { type: 'resync' }

const PAGE = 200

const state = reactive({
  items: [] as Summary[],
  total: 0,
  unread: 0,
  query: '',
  loading: false,
  connected: false,
  selectedId: null as string | null,
  info: null as Info | null,
  notify: false,
  scope: {} as Scope,
  mailboxes: { recipients: [] as MailboxCount[], projects: [] as MailboxCount[] },
  checked: new Set<string>(),
})

let ws: WebSocket | null = null
let retry = 0
let started = false
let searchTimer: ReturnType<typeof setTimeout> | undefined
let mailboxTimer: ReturnType<typeof setTimeout> | undefined

function inScope(m: Summary) {
  const { to, project } = state.scope
  if (project && m.project !== project) return false
  if (to) {
    const t = to.toLowerCase()
    const all = [...m.envelope_to, ...[...m.to, ...m.cc].map(a => a.address ?? '')]
    if (!all.some(a => a.toLowerCase() === t)) return false
  }
  return true
}

async function loadMailboxes() {
  const res = await $fetch<{ recipients: MailboxCount[], projects: MailboxCount[] }>('/api/mailboxes').catch(() => null)
  if (res) state.mailboxes = res
}

/** Counts change with almost every event; refresh them at most every 300 ms. */
function refreshMailboxes() {
  clearTimeout(mailboxTimer)
  mailboxTimer = setTimeout(loadMailboxes, 300)
}

function matchesQuery(m: Summary, q: string) {
  const terms = q.toLowerCase().split(/\s+/).filter(Boolean)
  if (!terms.length) return true
  const hay = [
    m.subject, m.snippet, m.envelope_from, ...m.envelope_to,
    ...[...m.from, ...m.to, ...m.cc].flatMap(a => [a.name, a.address]),
  ].filter(Boolean).join(' ').toLowerCase()
  return terms.every(t => hay.includes(t))
}

async function load(append = false) {
  state.loading = true
  try {
    const res = await $fetch<{ total: number, unread: number, items: Summary[] }>('/api/messages', {
      query: {
        q: state.query || undefined,
        to: state.scope.to,
        project: state.scope.project,
        limit: PAGE,
        offset: append ? state.items.length : 0,
      },
    })
    state.items = append ? [...state.items, ...res.items] : res.items
    state.total = res.total
    state.unread = res.unread
  }
  finally {
    state.loading = false
  }
}

async function loadInfo() {
  state.info = await $fetch<Info>('/api/info').catch(() => null)
}

function notifyNew(m: Summary) {
  if (!state.notify || document.hasFocus() || Notification.permission !== 'granted') return
  const from = m.from[0]?.name || m.from[0]?.address || m.envelope_from
  const n = new Notification(m.subject || '(no subject)', { body: `From ${from}`, tag: m.id, icon: '/favicon.svg' })
  n.onclick = () => { window.focus(); select(m.id) }
}

function onEvent(e: ServerEvent) {
  switch (e.type) {
    case 'created':
      if (inScope(e.message) && matchesQuery(e.message, state.query)) {
        state.items.unshift(e.message)
        state.total++
        state.unread++
      }
      if (state.info) state.info.messages++
      notifyNew(e.message)
      break
    case 'updated': {
      const i = state.items.findIndex(m => m.id === e.message.id)
      if (i >= 0) {
        const before = state.items[i]!
        if (before.read !== e.message.read) state.unread += e.message.read ? -1 : 1
        state.items[i] = e.message
      }
      break
    }
    case 'deleted': {
      const gone = new Set(e.ids)
      const removed = state.items.filter(m => gone.has(m.id))
      state.items = state.items.filter(m => !gone.has(m.id))
      for (const id of e.ids) state.checked.delete(id)
      state.total = Math.max(0, state.total - removed.length)
      state.unread = Math.max(0, state.unread - removed.filter(m => !m.read).length)
      if (state.info) state.info.messages = Math.max(0, state.info.messages - e.ids.length)
      if (state.selectedId && gone.has(state.selectedId)) select(null)
      break
    }
    case 'cleared':
      state.items = []
      state.total = 0
      state.unread = 0
      state.checked.clear()
      if (state.info) state.info.messages = 0
      select(null)
      break
    case 'resync':
      load()
      loadInfo()
      break
  }
  refreshMailboxes()
}

function connect() {
  const proto = location.protocol === 'https:' ? 'wss' : 'ws'
  ws = new WebSocket(`${proto}://${location.host}/api/events`)
  ws.onopen = () => {
    const wasReconnect = retry > 0
    state.connected = true
    retry = 0
    if (wasReconnect) { load(); loadInfo(); loadMailboxes() }
  }
  ws.onmessage = ev => onEvent(JSON.parse(ev.data))
  ws.onclose = () => {
    state.connected = false
    ws = null
    retry++
    setTimeout(connect, Math.min(10_000, 500 * 2 ** Math.min(retry, 5)))
  }
}

function select(id: string | null) {
  state.selectedId = id
  const hash = id ? `#${id}` : ''
  if (location.hash !== hash) history.replaceState(null, '', hash || location.pathname)
}

function selectRelative(step: number) {
  if (!state.items.length) return
  const i = state.items.findIndex(m => m.id === state.selectedId)
  const next = i < 0 ? 0 : Math.min(state.items.length - 1, Math.max(0, i + step))
  select(state.items[next]!.id)
  if (next >= state.items.length - 5 && state.items.length < state.total) load(true)
}

async function setRead(id: string, read: boolean) {
  await $fetch(`/api/messages/${id}`, { method: 'PATCH', body: { read } })
}

async function markAllRead() {
  await $fetch('/api/messages/read', { method: 'POST' })
}

async function remove(id: string) {
  // Move the selection to a neighbour before the item disappears.
  if (state.selectedId === id) {
    const i = state.items.findIndex(m => m.id === id)
    const next = state.items[i + 1] ?? state.items[i - 1]
    select(next?.id ?? null)
  }
  await $fetch(`/api/messages/${id}`, { method: 'DELETE' })
}

async function clearAll() {
  await $fetch('/api/messages', { method: 'DELETE' })
}

function setScope(scope: Scope) {
  state.scope = scope
  state.checked.clear()
  load()
}

function toggleChecked(id: string, range = false) {
  if (range && state.checked.size) {
    // Shift-click: select everything between the last checked row and this one.
    const ids = state.items.map(m => m.id)
    const last = [...state.checked].at(-1)!
    const i = ids.indexOf(last)
    const j = ids.indexOf(id)
    const a = Math.min(i, j)
    const b = Math.max(i, j)
    if (a >= 0) {
      for (const x of ids.slice(a, b + 1)) state.checked.add(x)
      return
    }
  }
  if (state.checked.has(id)) state.checked.delete(id)
  else state.checked.add(id)
}

function checkAll(on: boolean) {
  state.checked.clear()
  if (on) for (const m of state.items) state.checked.add(m.id)
}

async function bulk(action: 'delete' | 'read' | 'unread') {
  const ids = [...state.checked]
  if (!ids.length) return
  if (action === 'delete') {
    state.checked.clear()
    if (state.selectedId && ids.includes(state.selectedId)) select(null)
  }
  await $fetch('/api/messages/bulk', { method: 'POST', body: { ids, action } })
}

async function release(id: string, relay: string, to: string[]) {
  return await $fetch<{ ok: boolean, to: string[] }>(`/api/messages/${id}/release`, { method: 'POST', body: { relay, to } })
}

async function openAttached(id: string, index: number) {
  const res = await $fetch<{ id: string }>(`/api/messages/${id}/attachments/${index}/open`, { method: 'POST' })
  select(res.id)
}

function setQuery(q: string) {
  state.query = q
  clearTimeout(searchTimer)
  searchTimer = setTimeout(() => load(), 120)
}

async function toggleNotify() {
  if (state.notify) {
    state.notify = false
  }
  else {
    const p = await Notification.requestPermission()
    state.notify = p === 'granted'
  }
  localStorage.setItem('bailee:notify', state.notify ? '1' : '0')
}

function start() {
  if (started) return
  started = true
  state.notify = localStorage.getItem('bailee:notify') === '1'
    && 'Notification' in window && Notification.permission === 'granted'
  const initial = location.hash.slice(1)
  if (initial) state.selectedId = initial
  load()
  loadInfo()
  loadMailboxes()
  connect()
}

export function useMailbox() {
  return {
    state,
    start, load, select, selectRelative, setRead, markAllRead, remove, clearAll, setQuery, toggleNotify,
    setScope, toggleChecked, checkAll, bulk, release, openAttached,
  }
}

<script setup lang="ts">
const { state, select, setRead, remove } = useMailbox()

type Tab = 'html' | 'text' | 'headers' | 'raw'
type Width = 'full' | 'tablet' | 'phone'

const detail = ref<Detail | null>(null)
const error = ref<string | null>(null)
const tab = ref<Tab>('html')
const width = ref<Width>((typeof localStorage !== 'undefined' && localStorage.getItem('bailee:width') as Width) || 'full')
const raw = ref<string | null>(null)
const copied = ref(false)

watch(width, w => localStorage.setItem('bailee:width', w))

const live = computed(() => state.items.find(m => m.id === state.selectedId))
const isRead = computed(() => live.value?.read ?? detail.value?.read ?? true)

let seq = 0
watch(() => state.selectedId, async (id) => {
  const mine = ++seq
  raw.value = null
  error.value = null
  if (!id) { detail.value = null; return }
  try {
    const d = await $fetch<Detail>(`/api/messages/${id}`)
    if (mine !== seq) return
    detail.value = d
    if (tab.value === 'html' && !d.has_html) tab.value = 'text'
    else if (tab.value === 'text' && d.has_html && !d.text) tab.value = 'html'
    if (tab.value === 'raw') loadRaw()
    if (!d.read) setRead(id, true)
  }
  catch {
    if (mine === seq) { detail.value = null; error.value = 'This message no longer exists.' }
  }
}, { immediate: true })

async function loadRaw() {
  if (raw.value !== null || !detail.value) return
  raw.value = await $fetch<string>(`/api/messages/${detail.value.id}/raw`, { responseType: 'text' })
}
watch(tab, t => t === 'raw' && loadRaw())

const files = computed(() => detail.value?.attachments.filter(a => !(a.inline && a.content_id)) ?? [])

async function copyRaw() {
  await loadRaw()
  await navigator.clipboard.writeText(raw.value ?? '')
  copied.value = true
  setTimeout(() => (copied.value = false), 1200)
}

const tabs = computed(() => {
  const d = detail.value
  return ([
    ['html', 'HTML', !!d?.has_html],
    ['text', 'Text', !!d?.text],
    ['headers', 'Headers', true],
    ['raw', 'Source', true],
  ] as const).filter(t => t[2])
})

defineExpose({ toggleRead: () => detail.value && setRead(detail.value.id, !isRead.value) })
</script>

<template>
  <section class="view" :class="{ open: !!state.selectedId }">
    <div v-if="!state.selectedId" class="placeholder">
      <Icon name="mail" :size="40" />
      <p>Select a message to read it</p>
      <p class="kbd-hint"><kbd>j</kbd>/<kbd>k</kbd> navigate · <kbd>/</kbd> search · <kbd>u</kbd> unread · <kbd>⌫</kbd> delete</p>
    </div>

    <div v-else-if="error" class="placeholder"><p>{{ error }}</p></div>

    <template v-else-if="detail">
      <header class="head">
        <div class="toolbar">
          <button class="btn ghost back" title="Back" @click="select(null)"><Icon name="back" /></button>
          <div class="spacer" />
          <button class="btn ghost" :title="isRead ? 'Mark as unread (u)' : 'Mark as read (u)'" @click="setRead(detail.id, !isRead)">
            <Icon :name="isRead ? 'mail' : 'mailOpen'" />
          </button>
          <a class="btn ghost" title="Download .eml" :href="`/api/messages/${detail.id}/raw?download=1`"><Icon name="download" /></a>
          <button class="btn ghost danger" title="Delete (⌫)" @click="remove(detail.id)"><Icon name="trash" /></button>
        </div>

        <h1 class="subject">{{ detail.subject || '(no subject)' }}</h1>

        <div class="meta">
          <Avatar :label="displayName(detail.from[0], detail.envelope_from)" :size="40" />
          <div class="meta-lines">
            <div class="meta-from">
              <strong>{{ displayName(detail.from[0], detail.envelope_from) }}</strong>
              <span v-if="detail.from[0]?.name" class="muted">&lt;{{ detail.from[0]?.address }}&gt;</span>
            </div>
            <div class="meta-row">
              <span class="label">To</span>
              <span>{{ detail.to.map(formatAddress).join(', ') || '—' }}</span>
            </div>
            <div v-if="detail.cc.length" class="meta-row">
              <span class="label">Cc</span><span>{{ detail.cc.map(formatAddress).join(', ') }}</span>
            </div>
            <div class="meta-row muted">
              <span class="label">SMTP</span>
              <span>{{ detail.envelope_from || '<>' }} → {{ detail.envelope_to.join(', ') }}</span>
            </div>
          </div>
          <div class="meta-side muted">
            <time :datetime="detail.received_at">{{ longTime(detail.received_at) }}</time>
            <span>{{ formatSize(detail.size) }}</span>
          </div>
        </div>

        <div v-if="files.length" class="files">
          <a
            v-for="a in files" :key="a.index" class="file"
            :href="`/api/messages/${detail.id}/attachments/${a.index}`" :title="a.content_type"
          >
            <Icon name="paperclip" :size="14" />
            <span class="ellipsis">{{ a.filename || `attachment-${a.index + 1}` }}</span>
            <span class="muted">{{ formatSize(a.size) }}</span>
          </a>
        </div>

        <nav class="tabs">
          <div class="seg">
            <button v-for="[key, label] in tabs" :key="key" :class="{ on: tab === key }" @click="tab = key">{{ label }}</button>
          </div>
          <div class="spacer" />
          <div v-if="tab === 'html'" class="seg icons">
            <button :class="{ on: width === 'full' }" title="Desktop" @click="width = 'full'"><Icon name="monitor" /></button>
            <button :class="{ on: width === 'tablet' }" title="Tablet (768px)" @click="width = 'tablet'"><Icon name="tablet" /></button>
            <button :class="{ on: width === 'phone' }" title="Phone (375px)" @click="width = 'phone'"><Icon name="phone" /></button>
            <a :href="`/api/messages/${detail.id}/html`" target="_blank" title="Open in new tab"><Icon name="external" /></a>
          </div>
          <button v-if="tab === 'raw'" class="btn ghost small" @click="copyRaw">
            <Icon :name="copied ? 'check' : 'copy'" :size="14" /> {{ copied ? 'Copied' : 'Copy' }}
          </button>
        </nav>
      </header>

      <div class="body" :class="`tab-${tab}`">
        <div v-if="tab === 'html'" class="stage" :class="`w-${width}`">
          <iframe
            :key="detail.id" :src="`/api/messages/${detail.id}/html`"
            sandbox="allow-popups allow-popups-to-escape-sandbox" referrerpolicy="no-referrer" title="HTML preview"
          />
        </div>
        <pre v-else-if="tab === 'text'" class="text">{{ detail.text }}</pre>
        <table v-else-if="tab === 'headers'" class="headers">
          <tbody>
            <tr v-for="(h, i) in detail.headers" :key="i"><th>{{ h.name }}</th><td>{{ h.value }}</td></tr>
          </tbody>
        </table>
        <pre v-else class="text raw">{{ raw ?? 'Loading…' }}</pre>
      </div>
    </template>
  </section>
</template>

<style scoped>
.view { display: flex; flex-direction: column; min-width: 0; min-height: 0; background: var(--bg); }
.placeholder {
  margin: auto; display: grid; justify-items: center; gap: 6px;
  color: var(--text-3); text-align: center; padding: 24px;
}
.placeholder p { margin: 0; }
.kbd-hint { font-size: 12px; margin-top: 8px !important; }

.head { padding: 12px 24px 0; display: grid; gap: 14px; border-bottom: 1px solid var(--border); background: var(--panel); }
.toolbar { display: flex; gap: 4px; margin: 0 -8px -6px; }
.back { display: none; }
.subject { margin: 0; font-size: 22px; line-height: 1.25; font-weight: 650; letter-spacing: -.01em; overflow-wrap: anywhere; }

.meta { display: flex; gap: 12px; align-items: flex-start; }
.meta-lines { flex: 1; min-width: 0; display: grid; gap: 3px; font-size: 13px; }
.meta-from { font-size: 14px; display: flex; gap: 6px; flex-wrap: wrap; align-items: baseline; }
.meta-row { display: flex; gap: 8px; color: var(--text-2); overflow-wrap: anywhere; }
.label { flex: none; width: 38px; color: var(--text-3); font-size: 12px; text-transform: uppercase; letter-spacing: .04em; padding-top: 1px; }
.meta-side { display: grid; justify-items: end; gap: 3px; font-size: 12px; white-space: nowrap; }

.files { display: flex; flex-wrap: wrap; gap: 8px; }
.file {
  display: inline-flex; align-items: center; gap: 8px; max-width: 280px;
  padding: 6px 10px; border: 1px solid var(--border); border-radius: 8px;
  font-size: 13px; color: var(--text-1); text-decoration: none; background: var(--bg);
}
.file:hover { border-color: var(--accent); }

.tabs { display: flex; align-items: center; gap: 8px; padding-bottom: 10px; }
.seg { display: inline-flex; padding: 3px; gap: 2px; background: var(--hover); border-radius: 9px; }
.seg button, .seg a {
  all: unset; cursor: pointer; padding: 5px 12px; font-size: 13px; border-radius: 6px; color: var(--text-2);
  display: inline-grid; place-items: center;
}
.seg.icons button, .seg.icons a { padding: 5px 8px; }
.seg button:hover, .seg a:hover { color: var(--text-1); }
.seg button.on { background: var(--panel); color: var(--text-1); box-shadow: var(--shadow-sm); }

.body { flex: 1; min-height: 0; overflow: auto; }
.stage { height: 100%; display: flex; justify-content: center; background: var(--stage); }
.stage iframe { border: 0; width: 100%; height: 100%; background: #fff; transition: width .25s ease; }
.stage.w-tablet iframe, .stage.w-phone iframe { box-shadow: var(--shadow-lg); }
.stage.w-tablet { padding: 20px 0 0; } .stage.w-tablet iframe { width: 768px; max-width: 100%; border-radius: 12px 12px 0 0; }
.stage.w-phone { padding: 20px 0 0; } .stage.w-phone iframe { width: 375px; max-width: 100%; border-radius: 20px 20px 0 0; }

.text { margin: 0; padding: 24px; font: 13px/1.6 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-1); }
.raw { font-size: 12px; color: var(--text-2); }
.headers { border-collapse: collapse; margin: 16px 24px; font-size: 13px; }
.headers th { text-align: left; vertical-align: top; padding: 6px 16px 6px 0; color: var(--text-3); font-weight: 500; white-space: nowrap; font-family: var(--mono); font-size: 12px; }
.headers td { padding: 6px 0; overflow-wrap: anywhere; font-family: var(--mono); font-size: 12px; }
.headers tr + tr { border-top: 1px solid var(--border); }

@media (max-width: 820px) {
  .back { display: inline-flex; }
  .head { padding: 10px 16px 0; }
  .meta-side { display: none; }
  .subject { font-size: 19px; }
}
</style>

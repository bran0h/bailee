<script setup lang="ts">
const { state, select, setRead, remove, release, openAttached } = useMailbox()

type Tab = 'html' | 'text' | 'headers' | 'raw' | 'check'
type Width = 'full' | 'tablet' | 'phone'

const detail = ref<Detail | null>(null)
const error = ref<string | null>(null)
const tab = ref<Tab>('html')
const width = ref<Width>((typeof localStorage !== 'undefined' && localStorage.getItem('bailee:width') as Width) || 'full')
const raw = ref<string | null>(null)
const copied = ref(false)
const checkCounts = ref<{ errors: number, warnings: number } | null>(null)

watch(width, w => localStorage.setItem('bailee:width', w))

const dark = ref(typeof localStorage !== 'undefined' && localStorage.getItem('bailee:preview-dark') === '1')
watch(dark, d => localStorage.setItem('bailee:preview-dark', d ? '1' : '0'))
const htmlSrc = computed(() => detail.value ? `/api/messages/${detail.value.id}/html${dark.value ? '?theme=dark' : ''}` : '')

// Release to an upstream SMTP server
const relays = computed(() => state.info?.relays ?? [])
const releaseOpen = ref(false)
const relayName = ref('')
const releaseTo = ref('')
const releaseState = ref<{ busy: boolean, ok?: string, error?: string }>({ busy: false })
const relayPlaceholder = computed(() => {
  const r = relays.value.find(x => x.name === relayName.value)
  return r?.email || detail.value?.envelope_to.join(', ') || 'recipient@example.com'
})
function openRelease() {
  releaseOpen.value = !releaseOpen.value
  relayName.value ||= relays.value[0]?.name ?? ''
  releaseState.value = { busy: false }
}
async function doRelease() {
  if (!detail.value || !relayName.value) return
  releaseState.value = { busy: true }
  const to = releaseTo.value.split(/[,\s]+/).filter(Boolean)
  try {
    const res = await release(detail.value.id, relayName.value, to)
    releaseState.value = { busy: false, ok: `Sent to ${res.to.join(', ')}` }
  }
  catch (e: unknown) {
    const err = e as { data?: { error?: string }, message?: string }
    releaseState.value = { busy: false, error: err.data?.error ?? err.message ?? 'Release failed' }
  }
}

const live = computed(() => state.items.find(m => m.id === state.selectedId))
const isRead = computed(() => live.value?.read ?? detail.value?.read ?? true)

let seq = 0
watch(() => state.selectedId, async (id) => {
  const mine = ++seq
  raw.value = null
  releaseOpen.value = false
  checkCounts.value = null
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
    ['check', 'Check', true],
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
          <div v-if="relays.length" class="pop-wrap">
            <button class="btn ghost" :class="{ active: releaseOpen }" title="Release to a real SMTP server" @click="openRelease">
              <Icon name="send" />
            </button>
            <form v-if="releaseOpen" class="popover" @submit.prevent="doRelease">
              <strong>Release message</strong>
              <label>Relay
                <select v-model="relayName">
                  <option v-for="r in relays" :key="r.name" :value="r.name">{{ r.name }} ({{ r.host }})</option>
                </select>
              </label>
              <label>Recipients
                <input v-model="releaseTo" :placeholder="relayPlaceholder" spellcheck="false">
              </label>
              <p v-if="releaseState.ok" class="ok"><Icon name="check" :size="13" /> {{ releaseState.ok }}</p>
              <p v-if="releaseState.error" class="err">{{ releaseState.error }}</p>
              <div class="pop-actions">
                <button type="button" class="btn ghost small" @click="releaseOpen = false">Close</button>
                <button type="submit" class="btn primary small" :disabled="releaseState.busy">
                  <Icon name="send" :size="13" /> {{ releaseState.busy ? 'Sending…' : 'Send' }}
                </button>
              </div>
            </form>
          </div>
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
          <span v-for="a in files" :key="a.index" class="file">
            <a :href="`/api/messages/${detail.id}/attachments/${a.index}`" :title="`Download (${a.content_type})`">
              <Icon :name="a.is_message ? 'mail' : 'paperclip'" :size="14" />
              <span class="ellipsis">{{ a.filename || (a.is_message ? 'Attached email' : `attachment-${a.index + 1}`) }}</span>
              <span class="muted">{{ formatSize(a.size) }}</span>
            </a>
            <button v-if="a.is_message" class="file-open" title="Open as a message" @click="openAttached(detail.id, a.index)">
              Open
            </button>
          </span>
        </div>

        <nav class="tabs">
          <div class="seg">
            <button v-for="[key, label] in tabs" :key="key" :class="{ on: tab === key }" @click="tab = key">
              {{ label }}
              <span
                v-if="key === 'check' && checkCounts && (checkCounts.errors || checkCounts.warnings)"
                class="badge" :class="{ error: checkCounts.errors }"
                :title="`${checkCounts.errors} errors, ${checkCounts.warnings} warnings`"
              >{{ checkCounts.errors || checkCounts.warnings }}</span>
            </button>
          </div>
          <div class="spacer" />
          <div v-if="tab === 'html'" class="seg icons">
            <button :class="{ on: width === 'full' }" title="Desktop" @click="width = 'full'"><Icon name="monitor" /></button>
            <button :class="{ on: width === 'tablet' }" title="Tablet (768px)" @click="width = 'tablet'"><Icon name="tablet" /></button>
            <button :class="{ on: width === 'phone' }" title="Phone (375px)" @click="width = 'phone'"><Icon name="phone" /></button>
            <button :class="{ on: dark }" title="Simulate dark mode" @click="dark = !dark"><Icon name="contrast" /></button>
            <a :href="htmlSrc" target="_blank" title="Open in new tab"><Icon name="external" /></a>
          </div>
          <button v-if="tab === 'raw'" class="btn ghost small" @click="copyRaw">
            <Icon :name="copied ? 'check' : 'copy'" :size="14" /> {{ copied ? 'Copied' : 'Copy' }}
          </button>
        </nav>
      </header>

      <div class="body" :class="`tab-${tab}`">
        <div v-if="tab === 'html'" class="stage" :class="`w-${width}`">
          <iframe
            :key="htmlSrc" :src="htmlSrc" :style="{ colorScheme: dark ? 'dark' : 'light' }"
            sandbox="allow-popups allow-popups-to-escape-sandbox" referrerpolicy="no-referrer" title="HTML preview"
          />
        </div>
        <pre v-else-if="tab === 'text'" class="text">{{ detail.text }}</pre>
        <table v-else-if="tab === 'headers'" class="headers">
          <tbody>
            <tr v-for="(h, i) in detail.headers" :key="i"><th>{{ h.name }}</th><td>{{ h.value }}</td></tr>
          </tbody>
        </table>
        <Checks v-else-if="tab === 'check'" :detail="detail" @counts="checkCounts = $event" />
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
  display: inline-flex; align-items: center; max-width: 320px;
  border: 1px solid var(--border); border-radius: 8px; background: var(--bg); overflow: hidden;
}
.file:hover { border-color: var(--accent); }
.file a {
  display: inline-flex; align-items: center; gap: 8px; min-width: 0;
  padding: 6px 10px; font-size: 13px; color: var(--text-1); text-decoration: none;
}
.file-open {
  all: unset; cursor: pointer; padding: 6px 10px; font-size: 12.5px; font-weight: 600;
  color: var(--accent); border-left: 1px solid var(--border);
}
.file-open:hover { background: var(--accent-soft); }

.pop-wrap { position: relative; }
.btn.active { background: var(--hover); color: var(--text-1); }
.popover {
  position: absolute; z-index: 30; right: 0; top: 38px; width: 300px;
  display: grid; gap: 10px; padding: 14px;
  background: var(--panel); border: 1px solid var(--border); border-radius: 12px; box-shadow: var(--shadow-lg);
  font-size: 13px;
}
.popover label { display: grid; gap: 4px; color: var(--text-2); font-size: 12px; }
.popover select, .popover input {
  font: inherit; font-size: 13px; color: var(--text-1); background: var(--bg);
  border: 1px solid var(--border); border-radius: 8px; padding: 6px 8px;
}
.popover select:focus, .popover input:focus { outline: 2px solid var(--accent); outline-offset: -1px; }
.popover p { margin: 0; font-size: 12.5px; display: flex; gap: 6px; align-items: center; }
.popover .ok { color: #16a34a; }
.popover .err { color: var(--danger); }
.pop-actions { display: flex; justify-content: flex-end; gap: 6px; }

.tabs { display: flex; align-items: center; gap: 8px; padding-bottom: 10px; }
.seg { display: inline-flex; padding: 3px; gap: 2px; background: var(--hover); border-radius: 9px; }
.seg button, .seg a {
  all: unset; cursor: pointer; padding: 5px 12px; font-size: 13px; border-radius: 6px; color: var(--text-2);
  display: inline-grid; place-items: center;
}
.seg.icons button, .seg.icons a { padding: 5px 8px; }
.seg button:hover, .seg a:hover { color: var(--text-1); }
.badge {
  display: inline-grid; place-items: center; min-width: 16px; height: 16px; margin-left: 5px; padding: 0 4px;
  border-radius: 8px; font-size: 10.5px; font-weight: 700; color: #fff; background: #d97706;
}
.badge.error { background: var(--danger); }
.seg button { display: inline-flex; align-items: center; }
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

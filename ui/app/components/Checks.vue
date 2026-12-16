<script setup lang="ts">
import type { Finding, Level } from '~/composables/emailChecks'

const props = defineProps<{ detail: Detail }>()
const emit = defineEmits<{ counts: [{ errors: number, warnings: number }] }>()

interface Checked {
  kind: 'link' | 'image'
  url: string
  text: string | null
  outcome: 'ok' | 'broken' | 'error' | 'skipped'
  status: number | null
  final_url: string | null
  error: string | null
  ms: number
}

const html = ref<string | null>(null)
const basics = ref<Finding[]>([])
const compat = ref<Finding[]>([])
const resources = ref<{ kind: string, url: string, text: string | null }[]>([])
const linkResults = ref<Checked[] | null>(null)
const checking = ref(false)

async function run() {
  const d = props.detail
  linkResults.value = null
  html.value = d.has_html
    ? await $fetch<string>(`/api/messages/${d.id}/html`, { query: { source: 1 }, responseType: 'text' }).catch(() => null)
    : null
  const doc = html.value ? parseHtml(html.value) : null
  basics.value = basicChecks(d, html.value, doc)
  compat.value = html.value && doc ? compatibilityChecks(html.value, doc) : []
  resources.value = await $fetch<typeof resources.value>(`/api/messages/${d.id}/links`).catch(() => [])
  report()
}

function report() {
  const all = [...basics.value, ...compat.value, ...(linkResults.value ?? []).map(toFinding)]
  emit('counts', {
    errors: all.filter(f => f.level === 'error').length,
    warnings: all.filter(f => f.level === 'warn').length,
  })
}

function toFinding(c: Checked): Finding {
  return { level: c.outcome === 'ok' ? 'ok' : c.outcome === 'skipped' ? 'info' : 'error', title: c.url }
}

async function checkLinks() {
  checking.value = true
  try {
    linkResults.value = await $fetch<Checked[]>(`/api/messages/${props.detail.id}/check-links`, { method: 'POST' })
    report()
  }
  finally {
    checking.value = false
  }
}

watch(() => props.detail.id, run, { immediate: true })

const icon: Record<Level, 'alert' | 'info' | 'check'> = { error: 'alert', warn: 'alert', info: 'info', ok: 'check' }

type Row = Omit<Checked, 'outcome' | 'kind'> & { kind: string, outcome: Checked['outcome'] | null }
const rows = computed<Row[]>(() => linkResults.value
  ?? resources.value.map(r => ({ ...r, outcome: null, status: null, final_url: null, error: null, ms: 0 })))

const brokenCount = computed(() => linkResults.value?.filter(r => r.outcome === 'broken' || r.outcome === 'error').length ?? 0)
const httpCount = computed(() => resources.value.filter(r => /^https?:/i.test(r.url)).length)
</script>

<template>
  <div class="checks">
    <section>
      <h2>Basics</h2>
      <ul>
        <li v-for="(f, i) in basics" :key="i" :class="f.level">
          <Icon :name="icon[f.level]" :size="15" />
          <div><strong>{{ f.title }}</strong><p v-if="f.detail">{{ f.detail }}</p></div>
        </li>
      </ul>
    </section>

    <section v-if="detail.has_html">
      <h2>Client compatibility</h2>
      <ul>
        <li v-for="(f, i) in compat" :key="i" :class="f.level">
          <Icon :name="icon[f.level]" :size="15" />
          <div>
            <strong>{{ f.title }}</strong>
            <p v-if="f.detail">
              {{ f.detail }}
              <a v-if="f.link" :href="f.link" target="_blank" rel="noopener">caniemail.com ↗</a>
            </p>
          </div>
        </li>
      </ul>
      <p class="note">Checks a curated list of well-known gaps, not the full caniemail.com dataset.</p>
    </section>

    <section>
      <div class="section-head">
        <h2>Links &amp; images</h2>
        <button class="btn small" :class="linkResults ? 'ghost' : 'primary'" :disabled="checking || !httpCount" @click="checkLinks">
          <Icon name="link" :size="14" />
          {{ checking ? 'Checking…' : linkResults ? 'Check again' : `Check ${httpCount} URLs` }}
        </button>
      </div>
      <p v-if="!resources.length" class="note">No links or images found.</p>
      <p v-else-if="!linkResults" class="note">
        bailee requests each http(s) URL from the server (HEAD, falling back to GET) and reports its status.
      </p>
      <p v-else class="summary" :class="brokenCount ? 'error' : 'ok'">
        <Icon :name="brokenCount ? 'alert' : 'check'" :size="15" />
        {{ brokenCount ? `${brokenCount} broken` : 'All URLs resolve' }}
      </p>
      <table v-if="resources.length">
        <tbody>
          <tr v-for="(r, i) in rows" :key="i">
            <td class="kind">{{ r.kind }}</td>
            <td class="url">
              <a :href="r.url" target="_blank" rel="noopener noreferrer">{{ r.url }}</a>
              <span v-if="r.text" class="muted"> · {{ r.text }}</span>
              <span v-if="r.final_url" class="muted"> → {{ r.final_url }}</span>
            </td>
            <td v-if="r.outcome" class="status" :class="r.outcome">
              {{ r.outcome === 'skipped' ? 'skipped' : r.status ?? r.error }}
            </td>
          </tr>
        </tbody>
      </table>
    </section>
  </div>
</template>

<style scoped>
.checks { padding: 8px 24px 32px; display: grid; gap: 8px; max-width: 900px; }
section { display: grid; gap: 8px; }
h2 { margin: 16px 0 0; font-size: 13px; text-transform: uppercase; letter-spacing: .05em; color: var(--text-3); }
.section-head { display: flex; align-items: flex-end; justify-content: space-between; gap: 12px; }
ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
li {
  display: flex; gap: 10px; align-items: flex-start;
  padding: 9px 12px; border-radius: 10px; background: var(--panel); border: 1px solid var(--border);
}
li .icon { margin-top: 2px; }
li strong { font-weight: 550; font-size: 13.5px; }
li p { margin: 2px 0 0; color: var(--text-2); font-size: 12.5px; }
li p a { color: var(--accent); text-decoration: none; margin-left: 4px; }
.error .icon, .status.error, .status.broken, .summary.error { color: var(--danger); }
.warn .icon { color: #d97706; }
.info .icon { color: var(--text-3); }
.ok .icon, .status.ok, .summary.ok { color: #16a34a; }
.note { margin: 0; font-size: 12.5px; color: var(--text-3); }
.summary { margin: 0; display: flex; align-items: center; gap: 6px; font-weight: 550; font-size: 13.5px; }
table { border-collapse: collapse; font-size: 12.5px; width: 100%; }
td { padding: 6px 8px 6px 0; border-top: 1px solid var(--border); vertical-align: top; }
.kind { color: var(--text-3); width: 48px; }
.url { overflow-wrap: anywhere; font-family: var(--mono); font-size: 12px; }
.url a { color: var(--text-1); text-decoration: none; }
.url a:hover { text-decoration: underline; }
.status { white-space: nowrap; text-align: right; font-variant-numeric: tabular-nums; font-weight: 550; }
.status.skipped { color: var(--text-3); font-weight: 400; }
</style>

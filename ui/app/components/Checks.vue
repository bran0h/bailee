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

interface Deliverability {
  dkim: {
    status: 'pass' | 'fail' | 'none' | 'error'
    signatures: { domain: string | null, selector: string | null, result: string, detail: string | null }[]
  }
  spam: { score: number, threshold: number, rules: { id: string, points: number, description: string }[] }
}

const deliv = ref<Deliverability | null>(null)
const html = ref<string | null>(null)
const basics = ref<Finding[]>([])
const compat = ref<Finding[]>([])
const resources = ref<{ kind: string, url: string, text: string | null }[]>([])
const linkResults = ref<Checked[] | null>(null)
const checking = ref(false)

async function run() {
  const d = props.detail
  linkResults.value = null
  deliv.value = null
  const id = d.id
  $fetch<Deliverability>(`/api/messages/${id}/deliverability`)
    .then((r) => {
      if (props.detail.id === id) {
        deliv.value = r
        report()
      }
    })
    .catch(() => {})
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
  const all = [...deliverabilityFindings.value, ...basics.value, ...compat.value, ...(linkResults.value ?? []).map(toFinding)]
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

const spamLevel = computed<Level>(() => {
  const s = deliv.value?.spam
  if (!s) return 'info'
  return s.score >= s.threshold ? 'error' : s.score >= s.threshold / 2 ? 'warn' : 'ok'
})

const dkimFinding = computed<Finding | null>(() => {
  const d = deliv.value?.dkim
  if (!d) return null
  const domains = d.signatures.map(s => s.domain).filter(Boolean).join(', ')
  switch (d.status) {
    case 'pass': return { level: 'ok', title: `DKIM signature valid (${domains})` }
    case 'none': return { level: 'info', title: 'Not DKIM-signed', detail: 'Normal for development. Production mail should be signed, or Gmail and Yahoo may reject it.' }
    case 'error': return { level: 'info', title: 'DKIM could not be checked', detail: 'The signing key lookup (DNS) failed or timed out.' }
    default: return {
      level: 'error',
      title: `DKIM signature invalid${domains ? ` (${domains})` : ''}`,
      detail: d.signatures.map(s => s.detail).filter(Boolean).join('; ') || undefined,
    }
  }
})

const deliverabilityFindings = computed<Finding[]>(() => {
  if (!deliv.value) return []
  const out: Finding[] = [{ level: spamLevel.value, title: 'spam' }]
  if (dkimFinding.value) out.push(dkimFinding.value)
  return out
})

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
      <h2>Deliverability</h2>
      <p v-if="!deliv" class="note">Checking…</p>
      <template v-else>
        <div class="score" :class="spamLevel">
          <div class="score-num">
            <strong>{{ deliv.spam.score.toFixed(1) }}</strong>
            <span>/ {{ deliv.spam.threshold.toFixed(1) }}</span>
          </div>
          <div class="score-body">
            <strong>{{ spamLevel === 'error' ? 'Likely to be marked as spam' : spamLevel === 'warn' ? 'Some spam signals' : 'Low spam score' }}</strong>
            <div class="meter"><span :style="{ width: `${Math.min(100, deliv.spam.score / deliv.spam.threshold * 100)}%` }" /></div>
            <p>Heuristics in the spirit of SpamAssassin; 5.0 or more is usually treated as spam.</p>
          </div>
        </div>
        <ul>
          <li v-if="dkimFinding" :class="dkimFinding.level">
            <Icon :name="icon[dkimFinding.level]" :size="15" />
            <div><strong>{{ dkimFinding.title }}</strong><p v-if="dkimFinding.detail">{{ dkimFinding.detail }}</p></div>
          </li>
          <li v-for="r in deliv.spam.rules" :key="r.id" :class="r.points >= 1.5 ? 'error' : 'warn'">
            <span class="points">+{{ r.points.toFixed(1) }}</span>
            <div><strong>{{ r.description }}</strong><p class="rule-id">{{ r.id }}</p></div>
          </li>
        </ul>
      </template>
    </section>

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
.score {
  display: flex; gap: 16px; align-items: center;
  padding: 14px 16px; border-radius: 12px; background: var(--panel); border: 1px solid var(--border);
}
.score-num { display: flex; align-items: baseline; gap: 4px; min-width: 84px; }
.score-num strong { font-size: 30px; font-weight: 650; font-variant-numeric: tabular-nums; letter-spacing: -.02em; }
.score-num span { color: var(--text-3); font-size: 13px; }
.score-body { flex: 1; display: grid; gap: 6px; }
.score-body strong { font-size: 13.5px; font-weight: 600; }
.score-body p { margin: 0; color: var(--text-3); font-size: 12px; }
.meter { height: 6px; border-radius: 3px; background: var(--border); overflow: hidden; }
.meter span { display: block; height: 100%; border-radius: 3px; background: currentColor; transition: width .3s; }
.score.ok .score-num strong, .score.ok .meter { color: #16a34a; }
.score.warn .score-num strong, .score.warn .meter { color: #d97706; }
.score.error .score-num strong, .score.error .meter { color: var(--danger); }
.points {
  font-variant-numeric: tabular-nums; font-weight: 650; font-size: 12px; min-width: 30px;
  margin-top: 1px;
}
.warn .points { color: #d97706; }
.error .points { color: var(--danger); }
.rule-id { font-family: var(--mono); font-size: 11px !important; color: var(--text-3) !important; }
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

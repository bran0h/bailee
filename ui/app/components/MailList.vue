<script setup lang="ts">
const { state, select, load, toggleChecked } = useMailbox()

const now = ref(Date.now())
let tick: ReturnType<typeof setInterval>
onMounted(() => { tick = setInterval(() => (now.value = Date.now()), 30_000) })
onUnmounted(() => clearInterval(tick))

const listEl = ref<HTMLElement>()

function onScroll() {
  const el = listEl.value
  if (!el || state.loading || state.items.length >= state.total) return
  if (el.scrollTop + el.clientHeight > el.scrollHeight - 400) load(true)
}

// Keep the selected row visible during keyboard navigation.
watch(() => state.selectedId, async (id) => {
  await nextTick()
  listEl.value?.querySelector(`[data-id="${id}"]`)?.scrollIntoView({ block: 'nearest' })
})

function sender(m: Summary) {
  return displayName(m.from[0], m.envelope_from || 'Unknown sender')
}
</script>

<template>
  <section ref="listEl" class="list" aria-label="Messages" @scroll.passive="onScroll">
    <div v-if="!state.items.length && !state.loading" class="list-empty">
      <Icon name="inbox" :size="28" />
      <p v-if="state.query">No messages match “{{ state.query }}”.</p>
      <template v-else>
        <p><strong>Waiting for mail</strong></p>
        <p class="muted">
          Point your app’s SMTP at <code>{{ state.info?.smtp ?? 'localhost:1025' }}</code>
        </p>
      </template>
    </div>

    <TransitionGroup name="row" tag="ul">
      <li v-for="m in state.items" :key="m.id" :class="{ selecting: state.checked.size > 0, checked: state.checked.has(m.id) }">
        <button
          class="check" role="checkbox" :aria-checked="state.checked.has(m.id)" :aria-label="`Select ${m.subject || 'message'}`"
          @click="toggleChecked(m.id, $event.shiftKey)"
        >
          <Icon v-if="state.checked.has(m.id)" name="check" :size="13" />
        </button>
        <button
          class="row" :data-id="m.id"
          :class="{ unread: !m.read, active: m.id === state.selectedId }"
          @click="select(m.id)"
        >
          <Avatar :label="sender(m)" />
          <div class="row-main">
            <div class="row-top">
              <span class="row-from">{{ sender(m) }}</span>
              <time class="row-time" :datetime="m.received_at" :title="longTime(m.received_at)">
                {{ shortTime(m.received_at, now) }}
              </time>
            </div>
            <div class="row-subject">
              <span class="ellipsis">{{ m.subject || '(no subject)' }}</span>
              <Icon v-if="m.attachments" name="paperclip" :size="13" class="muted" />
            </div>
            <div class="row-snippet">
              <span class="row-to">→ {{ m.to.map(t => displayName(t)).join(', ') || m.envelope_to.join(', ') }}</span>
              · {{ m.snippet }}
            </div>
          </div>
        </button>
      </li>
    </TransitionGroup>

    <div v-if="state.loading && state.items.length" class="list-more muted">Loading…</div>
  </section>
</template>

<style scoped>
.list {
  overflow-y: auto;
  border-right: 1px solid var(--border);
  background: var(--panel);
}
ul { list-style: none; margin: 0; padding: 6px; }
li { position: relative; }
.check {
  all: unset; box-sizing: border-box; cursor: pointer;
  position: absolute; z-index: 1; left: 12px; top: 11px;
  width: 36px; height: 36px; border-radius: 50%;
  display: grid; place-items: center;
  opacity: 0; transition: opacity .12s;
}
.check::before {
  content: ''; position: absolute; inset: 9px; border-radius: 5px;
  border: 1.5px solid var(--text-3); background: var(--panel);
}
.check :deep(.icon) { position: relative; color: #fff; }
li:hover .check, li.selecting .check, .check:focus-visible { opacity: 1; }
li.checked .check::before { background: var(--accent); border-color: var(--accent); }
li.checked .row { background: var(--selected); }
.check:focus-visible::before { outline: 2px solid var(--accent); outline-offset: 2px; }
.row {
  all: unset;
  box-sizing: border-box;
  display: flex;
  gap: 12px;
  width: 100%;
  padding: 11px 12px;
  border-radius: 10px;
  cursor: pointer;
  position: relative;
  transition: background .12s;
}
.row:hover { background: var(--hover); }
.row:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
.row.active { background: var(--selected); }
.row.unread::before {
  content: '';
  position: absolute;
  left: 3px; top: 50%;
  width: 6px; height: 6px;
  margin-top: -3px;
  border-radius: 50%;
  background: var(--accent);
}
.row-main { min-width: 0; flex: 1; display: grid; gap: 2px; }
.row-top { display: flex; align-items: baseline; gap: 8px; }
.row-from { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; color: var(--text-2); }
.row-time { flex: none; font-size: 12px; color: var(--text-3); font-variant-numeric: tabular-nums; }
.row-subject { display: flex; align-items: center; gap: 6px; font-size: 14px; color: var(--text-1); }
.row.unread .row-subject, .row.unread .row-from { font-weight: 600; color: var(--text-1); }
.row-snippet {
  font-size: 12.5px; color: var(--text-3);
  display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden;
  line-height: 1.4;
}
.row-to { color: var(--text-2); }
.list-empty {
  display: grid; justify-items: center; gap: 4px;
  padding: 64px 24px; text-align: center; color: var(--text-2);
}
.list-empty p { margin: 0; }
.list-more { text-align: center; padding: 12px; font-size: 13px; }

.row-enter-from { opacity: 0; transform: translateY(-8px); }
.row-enter-active { transition: opacity .25s, transform .25s; }
.row-leave-active { display: none; }
</style>

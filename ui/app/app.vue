<script setup lang="ts">
const mb = useMailbox()
const { state } = mb

const search = ref<HTMLInputElement>()
const view = ref<{ toggleRead: () => void }>()
const confirmClear = ref(false)
let confirmTimer: ReturnType<typeof setTimeout>

type Theme = 'system' | 'light' | 'dark'
const theme = ref<Theme>('system')

function applyTheme() {
  const t = theme.value
  if (t === 'system') document.documentElement.removeAttribute('data-theme')
  else document.documentElement.dataset.theme = t
  localStorage.setItem('bailee:theme', t)
}
function cycleTheme() {
  theme.value = theme.value === 'system' ? 'light' : theme.value === 'light' ? 'dark' : 'system'
  applyTheme()
}

function clearAll() {
  if (!confirmClear.value) {
    confirmClear.value = true
    confirmTimer = setTimeout(() => (confirmClear.value = false), 3000)
    return
  }
  clearTimeout(confirmTimer)
  confirmClear.value = false
  mb.clearAll()
}

useHead({ title: () => (state.unread ? `(${state.unread}) bailee` : 'bailee') })

function onKey(e: KeyboardEvent) {
  const t = e.target as HTMLElement
  if (e.metaKey || e.ctrlKey || e.altKey) return
  if (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA') {
    if (e.key === 'Escape') { mb.setQuery(''); t.blur() }
    if (e.key === 'ArrowDown' || e.key === 'Enter') { t.blur(); mb.selectRelative(state.selectedId ? 1 : 0); e.preventDefault() }
    return
  }
  switch (e.key) {
    case 'j': case 'ArrowDown': mb.selectRelative(1); break
    case 'k': case 'ArrowUp': mb.selectRelative(-1); break
    case '/': search.value?.focus(); break
    case 'u': view.value?.toggleRead(); break
    case 'Escape': mb.select(null); break
    case 'Delete': case 'Backspace': case '#': if (state.selectedId) mb.remove(state.selectedId); break
    default: return
  }
  e.preventDefault()
}

onMounted(() => {
  theme.value = (localStorage.getItem('bailee:theme') as Theme) || 'system'
  applyTheme()
  mb.start()
  window.addEventListener('keydown', onKey)
})
onUnmounted(() => window.removeEventListener('keydown', onKey))
</script>

<template>
  <div class="app" :class="{ reading: !!state.selectedId }">
    <header class="topbar">
      <div class="brand">
        <img src="/favicon.svg" alt="" width="26" height="26">
        <span>bailee</span>
      </div>

      <label class="search">
        <Icon name="search" class="muted" />
        <input
          ref="search" :value="state.query" type="search" placeholder="Search subject, sender, recipient…"
          spellcheck="false" autocomplete="off" @input="mb.setQuery(($event.target as HTMLInputElement).value)"
        >
        <kbd v-if="!state.query">/</kbd>
      </label>

      <div class="actions">
        <span class="status" :class="{ on: state.connected }" :title="state.connected ? 'Live' : 'Reconnecting…'">
          <i />{{ state.connected ? 'Live' : 'Offline' }}
        </span>
        <span v-if="state.info" class="chip" title="SMTP address">SMTP {{ state.info.smtp }}</span>
        <button class="btn ghost" :title="state.notify ? 'Disable notifications' : 'Enable desktop notifications'" @click="mb.toggleNotify">
          <Icon :name="state.notify ? 'bell' : 'bellOff'" />
        </button>
        <button class="btn ghost" :title="`Theme: ${theme}`" @click="cycleTheme">
          <Icon :name="theme === 'light' ? 'sun' : theme === 'dark' ? 'moon' : 'monitor'" />
        </button>
      </div>
    </header>

    <div class="subbar">
      <span class="count">
        <strong>{{ state.total }}</strong> {{ state.total === 1 ? 'message' : 'messages' }}
        <template v-if="state.unread"> · <span class="accent">{{ state.unread }} unread</span></template>
      </span>
      <div class="spacer" />
      <button class="btn ghost small" :disabled="!state.unread" @click="mb.markAllRead"><Icon name="checks" :size="14" /> Mark all read</button>
      <button class="btn ghost small danger" :class="{ confirm: confirmClear }" :disabled="!state.total && !confirmClear" @click="clearAll">
        <Icon name="trash" :size="14" /> {{ confirmClear ? 'Click again to delete all' : 'Delete all' }}
      </button>
    </div>

    <main class="panes">
      <MailList />
      <MailView ref="view" />
    </main>
  </div>
</template>

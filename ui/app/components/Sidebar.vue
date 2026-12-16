<script setup lang="ts">
const { state, setScope } = useMailbox()

const isAll = computed(() => !state.scope.to && !state.scope.project)

function pick(scope: Scope) {
  setScope(scope)
  emit('picked')
}
const emit = defineEmits<{ picked: [] }>()
</script>

<template>
  <nav class="sidebar" aria-label="Mailboxes">
    <button class="item" :class="{ on: isAll }" @click="pick({})">
      <Icon name="inbox" />
      <span class="name">All mail</span>
      <span class="count">{{ state.info?.messages ?? '' }}</span>
    </button>

    <template v-if="state.mailboxes.projects.length">
      <h3>Projects</h3>
      <button
        v-for="p in state.mailboxes.projects" :key="p.name" class="item"
        :class="{ on: state.scope.project === p.name }" :title="`X-Bailee-Project: ${p.name}`"
        @click="pick({ project: p.name })"
      >
        <Icon name="folder" />
        <span class="name">{{ p.name }}</span>
        <span class="count" :class="{ unread: p.unread }">{{ p.unread || p.total }}</span>
      </button>
    </template>

    <template v-if="state.mailboxes.recipients.length">
      <h3>Recipients</h3>
      <button
        v-for="r in state.mailboxes.recipients" :key="r.name" class="item"
        :class="{ on: state.scope.to === r.name }" :title="r.name"
        @click="pick({ to: r.name })"
      >
        <Avatar :label="r.name" :size="20" />
        <span class="name">{{ r.name }}</span>
        <span class="count" :class="{ unread: r.unread }">{{ r.unread || r.total }}</span>
      </button>
    </template>

    <div class="spacer" />
    <footer v-if="state.info" class="foot">
      <span :title="state.info.persistent ? 'Messages are saved to disk' : 'Messages are lost on restart (use --storage)'">
        <Icon name="database" :size="13" /> {{ state.info.persistent ? 'Saved to disk' : 'In memory' }}
      </span>
      <span>v{{ state.info.version }}</span>
    </footer>
  </nav>
</template>

<style scoped>
.sidebar {
  display: flex; flex-direction: column; gap: 1px;
  padding: 8px; overflow-y: auto;
  background: var(--panel); border-right: 1px solid var(--border);
}
h3 {
  margin: 14px 10px 4px; font-size: 11px; font-weight: 600;
  text-transform: uppercase; letter-spacing: .06em; color: var(--text-3);
}
.item {
  all: unset; box-sizing: border-box; cursor: pointer;
  display: flex; align-items: center; gap: 10px;
  padding: 7px 10px; border-radius: 8px; font-size: 13.5px; color: var(--text-2);
}
.item:hover { background: var(--hover); color: var(--text-1); }
.item.on { background: var(--selected); color: var(--text-1); font-weight: 550; }
.item:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
.name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.count { font-size: 12px; color: var(--text-3); font-variant-numeric: tabular-nums; }
.count.unread { color: var(--accent); font-weight: 600; }
.foot {
  display: flex; justify-content: space-between; gap: 8px; padding: 10px 10px 4px;
  font-size: 11.5px; color: var(--text-3);
}
.foot span { display: inline-flex; align-items: center; gap: 5px; }
</style>

<script setup lang="ts">
const props = defineProps<{ label: string, size?: number }>()
const style = computed(() => {
  const h = hue(props.label)
  const s = props.size ?? 36
  return {
    '--h': h,
    'width': `${s}px`,
    'height': `${s}px`,
    'fontSize': `${Math.round(s * 0.38)}px`,
  }
})
</script>

<template>
  <span class="avatar" :style="style">{{ initials(props.label) }}</span>
</template>

<style scoped>
.avatar {
  flex: none;
  display: inline-grid;
  place-items: center;
  border-radius: 50%;
  font-weight: 600;
  letter-spacing: .02em;
  color: hsl(var(--h) 70% var(--avatar-fg-l));
  background: hsl(var(--h) 80% var(--avatar-bg-l));
}
</style>

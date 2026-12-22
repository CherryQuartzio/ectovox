<script setup lang="ts">
import { ref, useId } from 'vue';
import type { TagFilterMode } from '@/lib/api';

const props = defineProps<{
  mode: TagFilterMode;
  tags: string[];
  placeholder?: string;
}>();

const emit = defineEmits<{
  'update:mode': [value: TagFilterMode];
  'update:tags': [value: string[]];
}>();

const draft = ref('');
const inputId = `ev-tag-input-${useId()}`;

function onModeKeydown(e: KeyboardEvent): void {
  if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return;
  e.preventDefault();
  const next: TagFilterMode = props.mode === 'exclude' ? 'include' : 'exclude';
  emit('update:mode', next);
  const group = e.currentTarget as HTMLElement | null;
  const target = group?.querySelector<HTMLElement>(`[data-mode="${next}"]`);
  target?.focus();
}

function addTag(): void {
  const val = draft.value.trim();
  if (!val) return;
  if (!props.tags.some((t) => t.toLowerCase() === val.toLowerCase())) {
    emit('update:tags', [...props.tags, val]);
  }
  draft.value = '';
}

function removeTag(tag: string): void {
  emit(
    'update:tags',
    props.tags.filter((t) => t !== tag),
  );
}
</script>

<template>
  <div style="display: flex; flex-direction: column; gap: 0.65rem;">
    <div style="display: flex; align-items: center; justify-content: space-between; gap: 0.5rem; flex-wrap: wrap;">
      <span class="pt-field-label" style="margin: 0;">Tag filter mode</span>
      <div class="pt-tablist" role="radiogroup" aria-label="Tag filter mode" @keydown="onModeKeydown">
        <button
          type="button"
          data-mode="exclude"
          class="pt-tab-btn"
          :class="{ 'is-active': props.mode === 'exclude' }"
          role="radio"
          :tabindex="props.mode === 'exclude' ? 0 : -1"
          :aria-checked="props.mode === 'exclude'"
          @click="emit('update:mode', 'exclude')"
        >
          Exclude tags
        </button>
        <button
          type="button"
          data-mode="include"
          class="pt-tab-btn"
          :class="{ 'is-active': props.mode === 'include' }"
          role="radio"
          :tabindex="props.mode === 'include' ? 0 : -1"
          :aria-checked="props.mode === 'include'"
          @click="emit('update:mode', 'include')"
        >
          Include only
        </button>
      </div>
    </div>

    <p class="pr-card-desc" style="font-size: 0.82rem;">
      <template v-if="props.mode === 'exclude'">
        Index every published page <strong>except</strong> those carrying any tag below.
      </template>
      <template v-else>
        <strong>Only</strong> index pages carrying at least one tag listed below.
      </template>
    </p>

    <div v-if="props.tags.length" style="display: flex; flex-wrap: wrap; gap: 0.4rem;">
      <span v-for="tag in props.tags" :key="tag" class="ev-chip font-mono-code">
        {{ tag }}
        <button type="button" :aria-label="`Remove ${tag}`" @click="removeTag(tag)">&times;</button>
      </span>
    </div>

    <div style="display: flex; gap: 0.5rem;">
      <label class="sr-only" :for="inputId">Add hidden tag rule</label>
      <input
        :id="inputId"
        v-model="draft"
        class="pt-input font-mono-code"
        :placeholder="props.placeholder || 'Add hidden tag (e.g. #no-ai)'"
        @keydown.enter.prevent="addTag"
      />
      <button type="button" class="pt-btn" style="flex-shrink: 0; min-height: 38px;" @click="addTag">
        Add tag
      </button>
    </div>
  </div>
</template>

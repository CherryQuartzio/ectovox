<script setup lang="ts" generic="T extends string | number = string">
import { computed, nextTick, onMounted, onUnmounted, ref, useId } from 'vue';

export interface DropdownOption<V extends string | number = string> {
  value: V;
  label: string;
}

const props = withDefaults(
  defineProps<{
    modelValue: T;
    options: DropdownOption<T>[];
    labelledBy?: string;
    label?: string;
    disabled?: boolean;
  }>(),
  {
    labelledBy: undefined,
    label: undefined,
    disabled: false,
  },
);

const emit = defineEmits<{
  'update:modelValue': [value: T];
}>();

const uid = useId();
const triggerId = `ev-dd-trigger-${uid}`;
const menuId = `ev-dd-menu-${uid}`;

const rootRef = ref<HTMLElement | null>(null);
const triggerRef = ref<HTMLButtonElement | null>(null);
const menuRef = ref<HTMLUListElement | null>(null);

const isOpen = ref(false);
const activeIndex = ref(0);

const selectedIndex = computed(() => {
  const idx = props.options.findIndex((o) => o.value === props.modelValue);
  return idx >= 0 ? idx : 0;
});

const selectedLabel = computed(
  () => props.options[selectedIndex.value]?.label ?? String(props.modelValue ?? ''),
);

function optionId(idx: number): string {
  return `${menuId}-opt-${idx}`;
}

function scrollActiveIntoView(): void {
  void nextTick(() => {
    const el = document.getElementById(optionId(activeIndex.value));
    el?.scrollIntoView({ block: 'nearest' });
  });
}

function openMenu(initialIndex?: number): void {
  if (props.disabled || props.options.length === 0) return;
  isOpen.value = true;
  activeIndex.value =
    typeof initialIndex === 'number'
      ? Math.max(0, Math.min(props.options.length - 1, initialIndex))
      : selectedIndex.value;
  void nextTick(() => {
    menuRef.value?.focus({ preventScroll: true });
    scrollActiveIntoView();
  });
}

function closeMenu(restoreFocus = false): void {
  if (!isOpen.value) return;
  isOpen.value = false;
  if (restoreFocus) {
    triggerRef.value?.focus({ preventScroll: true });
  }
}

function selectIndex(idx: number): void {
  const opt = props.options[idx];
  if (!opt) return;
  emit('update:modelValue', opt.value);
  closeMenu(true);
}

function onTriggerKeydown(e: KeyboardEvent): void {
  if (props.disabled) return;
  if (e.key === 'ArrowDown' || e.key === 'Enter' || e.key === ' ') {
    e.preventDefault();
    openMenu();
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    openMenu(props.options.length - 1);
  }
}

function onMenuKeydown(e: KeyboardEvent): void {
  const max = props.options.length - 1;
  if (e.key === 'Escape') {
    e.preventDefault();
    closeMenu(true);
  } else if (e.key === 'ArrowDown') {
    e.preventDefault();
    activeIndex.value = Math.min(max, activeIndex.value + 1);
    scrollActiveIntoView();
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    activeIndex.value = Math.max(0, activeIndex.value - 1);
    scrollActiveIntoView();
  } else if (e.key === 'Home') {
    e.preventDefault();
    activeIndex.value = 0;
    scrollActiveIntoView();
  } else if (e.key === 'End') {
    e.preventDefault();
    activeIndex.value = max;
    scrollActiveIntoView();
  } else if (e.key === 'Enter' || e.key === ' ') {
    e.preventDefault();
    selectIndex(activeIndex.value);
  } else if (e.key === 'Tab') {
    closeMenu(false);
  }
}

function onDocumentPointerDown(e: MouseEvent): void {
  if (!isOpen.value || !rootRef.value) return;
  if (!rootRef.value.contains(e.target as Node)) {
    closeMenu(false);
  }
}

onMounted(() => document.addEventListener('mousedown', onDocumentPointerDown));
onUnmounted(() => document.removeEventListener('mousedown', onDocumentPointerDown));
</script>

<template>
  <div ref="rootRef" class="pt-dropdown" :class="{ 'is-open': isOpen }">
    <button
      :id="triggerId"
      ref="triggerRef"
      type="button"
      class="pt-dropdown-trigger"
      aria-haspopup="listbox"
      :aria-expanded="isOpen ? 'true' : 'false'"
      :aria-controls="menuId"
      :aria-labelledby="labelledBy ? `${labelledBy} ${triggerId}` : undefined"
      :disabled="disabled"
      @click="isOpen ? closeMenu(false) : openMenu()"
      @keydown="onTriggerKeydown"
    >
      <span class="pt-dropdown-label">{{ selectedLabel }}</span>
      <svg
        class="pt-dropdown-chevron"
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="2.2"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <polyline points="6 9 12 15 18 9" />
      </svg>
    </button>

    <ul
      v-show="isOpen"
      :id="menuId"
      ref="menuRef"
      class="pt-dropdown-menu"
      role="listbox"
      tabindex="-1"
      :aria-labelledby="labelledBy || triggerId"
      :aria-activedescendant="isOpen ? optionId(activeIndex) : undefined"
      @keydown="onMenuKeydown"
    >
      <li
        v-for="(opt, idx) in options"
        :id="optionId(idx)"
        :key="String(opt.value)"
        role="option"
        class="pt-dropdown-option"
        :class="{
          'is-selected': opt.value === modelValue,
          'is-active': idx === activeIndex,
        }"
        :aria-selected="opt.value === modelValue ? 'true' : 'false'"
        @mouseenter="activeIndex = idx"
        @click="selectIndex(idx)"
      >
        <span class="pt-dropdown-option-text">{{ opt.label }}</span>
        <svg
          class="pt-dropdown-option-check"
          width="15"
          height="15"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="2.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <polyline points="20 6 9 17 4 12" />
        </svg>
      </li>
    </ul>
  </div>
</template>

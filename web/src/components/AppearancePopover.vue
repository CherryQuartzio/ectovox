<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue';

type ThemeMode = 'auto' | 'light' | 'dark';

const props = defineProps<{
  open: boolean;
  anchor: HTMLElement | null;
}>();

const emit = defineEmits<{
  close: [restoreFocus: boolean];
}>();

const THEME_KEY = 'ectovox_theme';
const dialogRef = ref<HTMLElement | null>(null);
const theme = ref<ThemeMode>('auto');
const stylePos = ref<Record<string, string>>({});

function syncMeta(mode: ThemeMode): void {
  const meta = document.querySelector('meta[name="theme-color"]');
  if (!meta) return;
  const prefersDark = Boolean(window.matchMedia?.('(prefers-color-scheme: dark)').matches);
  const dark = mode === 'dark' || (mode === 'auto' && prefersDark);
  meta.setAttribute('content', dark ? '#131416' : '#f0efed');
}

function applyTheme(next: ThemeMode): void {
  theme.value = next;
  document.documentElement.setAttribute('data-theme', next);
  try {
    localStorage.setItem(THEME_KEY, next);
  } catch {
    // ignore storage errors
  }
  syncMeta(next);
}

function reposition(): void {
  if (!props.anchor || !dialogRef.value) return;
  const rect = props.anchor.getBoundingClientRect();
  const popW = dialogRef.value.offsetWidth || 260;
  const popH = dialogRef.value.offsetHeight || 118;
  let left = rect.left;
  if (left + popW > window.innerWidth - 14) {
    left = window.innerWidth - popW - 14;
  }
  let top = rect.top - popH - 8;
  if (top < 14) {
    top = rect.bottom + 8;
  }
  stylePos.value = { left: `${Math.max(14, left)}px`, top: `${top}px` };
}

function onRadiogroupKeydown(e: KeyboardEvent): void {
  if (!['ArrowRight', 'ArrowDown', 'ArrowLeft', 'ArrowUp'].includes(e.key)) return;
  const group = e.currentTarget as HTMLElement | null;
  if (!group) return;
  const items = Array.from(group.querySelectorAll<HTMLElement>('[role="radio"]'));
  const idx = items.indexOf(document.activeElement as HTMLElement);
  if (idx === -1) return;
  e.preventDefault();
  const delta = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : -1;
  const nextEl = items[(idx + delta + items.length) % items.length];
  nextEl.focus();
  nextEl.click();
}

function onKeydown(e: KeyboardEvent): void {
  if (!props.open) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    emit('close', true);
  } else if (e.key === 'Tab' && dialogRef.value) {
    const items = Array.from(
      dialogRef.value.querySelectorAll<HTMLElement>('button:not([disabled]):not([tabindex="-1"])'),
    );
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    } else if (!items.includes(document.activeElement as HTMLElement)) {
      e.preventDefault();
      first.focus();
    }
  }
}

function onPointerDown(e: MouseEvent): void {
  if (!props.open || !dialogRef.value) return;
  const target = e.target as Node;
  if (!dialogRef.value.contains(target) && !props.anchor?.contains(target)) {
    emit('close', false);
  }
}

watch(
  () => props.open,
  async (val) => {
    if (val) {
      await nextTick();
      reposition();
      const active = dialogRef.value?.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]');
      active?.focus({ preventScroll: true });
    }
  },
);

onMounted(() => {
  const attr = document.documentElement.getAttribute('data-theme');
  if (attr === 'light' || attr === 'dark' || attr === 'auto') {
    theme.value = attr;
  }
  syncMeta(theme.value);
  document.addEventListener('keydown', onKeydown);
  document.addEventListener('mousedown', onPointerDown);
  window.addEventListener('resize', reposition);
});

onUnmounted(() => {
  document.removeEventListener('keydown', onKeydown);
  document.removeEventListener('mousedown', onPointerDown);
  window.removeEventListener('resize', reposition);
});
</script>

<template>
  <div
    v-if="props.open"
    ref="dialogRef"
    class="site-personalize-dialog"
    :style="stylePos"
    role="dialog"
    aria-modal="true"
    aria-label="Appearance settings"
  >
    <div class="site-personalize-title">Theme</div>
    <div class="site-theme-grid" role="radiogroup" aria-label="Theme" @keydown="onRadiogroupKeydown">
      <button
        type="button"
        class="site-theme-option"
        role="radio"
        :tabindex="theme === 'auto' ? 0 : -1"
        :aria-checked="theme === 'auto' ? 'true' : 'false'"
        title="System sync"
        @click="applyTheme('auto')"
      >
        <span class="site-theme-circle" aria-hidden="true">
          <svg width="34" height="34" viewBox="0 0 34 34" style="display:block;width:34px;height:34px;border-radius:50%;" aria-hidden="true">
            <defs><clipPath id="ev-theme-auto-clip"><circle cx="17" cy="17" r="16" /></clipPath></defs>
            <g clip-path="url(#ev-theme-auto-clip)">
              <rect x="0" y="0" width="34" height="34" fill="#f8f7f5" />
              <polygon points="34,0 34,34 0,34" fill="#1c1e22" />
            </g>
            <circle class="site-theme-auto-stroke" cx="17" cy="17" r="16" fill="none" stroke-width="1" />
          </svg>
        </span>
        <span class="site-theme-option-text">Auto</span>
      </button>

      <button
        type="button"
        class="site-theme-option"
        role="radio"
        :tabindex="theme === 'light' ? 0 : -1"
        :aria-checked="theme === 'light' ? 'true' : 'false'"
        title="Light theme"
        @click="applyTheme('light')"
      >
        <span class="site-theme-circle site-theme-circle-light" aria-hidden="true" />
        <span class="site-theme-option-text">Light</span>
      </button>

      <button
        type="button"
        class="site-theme-option"
        role="radio"
        :tabindex="theme === 'dark' ? 0 : -1"
        :aria-checked="theme === 'dark' ? 'true' : 'false'"
        title="Dark theme"
        @click="applyTheme('dark')"
      >
        <span class="site-theme-circle site-theme-circle-dark" aria-hidden="true" />
        <span class="site-theme-option-text">Dark</span>
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { useRoute } from 'vue-router';
import AppearancePopover from '@/components/AppearancePopover.vue';

const emit = defineEmits<{
  signOut: [];
}>();

interface NavItem {
  to: string;
  name: string;
  label: string;
  icon: string;
  desc: string;
}

const NAV_GROUPS: Array<{ label: string; items: NavItem[] }> = [
  {
    label: 'General',
    items: [
      { to: '/', name: 'overview', label: 'Overview', icon: 'fa-solid fa-gauge', desc: 'Indexing health, configured pipelines, and quick links across Ectovox settings.' },
      { to: '/assistant', name: 'assistant', label: 'Assistant & Guardrails', icon: 'fa-solid fa-shield-halved', desc: 'Site identity, system prompt template, refusal message, and hybrid topic classifier.' },
    ],
  },
  {
    label: 'Content & Index',
    items: [
      { to: '/sources', name: 'sources', label: 'Sources', icon: 'fa-solid fa-database', desc: 'Configure Ghost CMS and Quartz static site pipelines with per-source exclude or include tag modes.' },
      { to: '/embeddings', name: 'embeddings', label: 'Embeddings', icon: 'fa-solid fa-cube', desc: 'Select a preset fastembed model, pull a custom ONNX model from Hugging Face, or connect an external API.' },
      { to: '/index', name: 'index', label: 'Index & Chunking', icon: 'fa-solid fa-layer-group', desc: 'Tune chunking, hybrid retrieval, refresh schedule, and inspect indexed documents.' },
    ],
  },
  {
    label: 'Models & Security',
    items: [
      { to: '/models', name: 'models', label: 'Models', icon: 'fa-solid fa-sliders', desc: 'Define frontend display names mapped to OpenAI-compatible or Anthropic endpoints.' },
      { to: '/access', name: 'access', label: 'Limits & Access', icon: 'fa-solid fa-lock', desc: 'CORS origins, rate limits, daily token budgets, webhook secret, and admin password.' },
    ],
  },
];

const route = useRoute();
const allItems = NAV_GROUPS.flatMap((g) => g.items);
const activeItem = computed(() => allItems.find((i) => i.name === route.name) || allItems[0]);

const drawerOpen = ref(false);
const drawerTriggerRef = ref<HTMLButtonElement | null>(null);
const appearanceOpen = ref(false);
const appearanceAnchor = ref<HTMLElement | null>(null);

function toggleAppearance(e: MouseEvent): void {
  const el = e.currentTarget as HTMLElement;
  if (appearanceOpen.value && appearanceAnchor.value === el) {
    appearanceOpen.value = false;
    appearanceAnchor.value = null;
  } else {
    appearanceAnchor.value = el;
    appearanceOpen.value = true;
  }
}

function closeAppearance(restoreFocus: boolean): void {
  const prev = appearanceAnchor.value;
  appearanceOpen.value = false;
  appearanceAnchor.value = null;
  if (restoreFocus && prev) {
    prev.focus({ preventScroll: true });
  }
}

function closeDrawer(restoreFocus = false): void {
  drawerOpen.value = false;
  if (restoreFocus) {
    drawerTriggerRef.value?.focus({ preventScroll: true });
  }
}

function onGlobalKeydown(e: KeyboardEvent): void {
  if (e.key === 'Escape' && drawerOpen.value && !appearanceOpen.value) {
    closeDrawer(true);
  }
}

onMounted(() => document.addEventListener('keydown', onGlobalKeydown));
onUnmounted(() => document.removeEventListener('keydown', onGlobalKeydown));
</script>

<template>
  <!-- Mobile Drawer (<= 820px) -->
  <div v-if="drawerOpen" role="dialog" aria-modal="true" aria-label="Ectovox Settings navigation">
    <div class="ev-drawer-backdrop" @click="closeDrawer(false)" />
    <aside class="ev-drawer-panel">
      <div style="display:flex;align-items:center;justify-content:space-between;padding:0 0.35rem 0.75rem;border-bottom:1px solid var(--ev-accent-border);">
        <span style="font-size:1.05rem;font-weight:700;color:var(--ev-contrast);">Ectovox Settings</span>
        <button type="button" class="pt-btn pt-btn-xs" aria-label="Close navigation" @click="closeDrawer(true)">
          <i class="fa-solid fa-xmark" aria-hidden="true" />
        </button>
      </div>

      <nav aria-label="Admin sections">
        <div v-for="group in NAV_GROUPS" :key="group.label" class="ev-nav-group">
          <div class="ev-nav-group-label">{{ group.label }}</div>
          <div class="ev-nav-list">
            <router-link
              v-for="item in group.items"
              :key="item.name"
              :to="item.to"
              class="ev-nav-item"
              :class="{ 'is-active': route.name === item.name }"
              :aria-current="route.name === item.name ? 'page' : undefined"
              @click="closeDrawer(false)"
            >
              <i :class="item.icon" aria-hidden="true" />
              {{ item.label }}
            </router-link>
          </div>
        </div>
      </nav>

      <div class="ev-sidebar-footer">
        <button
          type="button"
          class="ev-nav-item"
          aria-haspopup="dialog"
          :aria-expanded="appearanceOpen ? 'true' : 'false'"
          @click="toggleAppearance"
        >
          <i class="fa-solid fa-circle-half-stroke" aria-hidden="true" />
          Appearance
        </button>
        <button type="button" class="ev-nav-item" @click="emit('signOut')">
          <i class="fa-solid fa-right-from-bracket" aria-hidden="true" />
          Sign out
        </button>
      </div>
    </aside>
  </div>

  <!-- Appearance Popover (Auto / Light / Dark only) -->
  <AppearancePopover :open="appearanceOpen" :anchor="appearanceAnchor" @close="closeAppearance" />

  <div class="ev-layout">
    <!-- Full-height sticky sidebar (no top header; icon-free title) -->
    <aside class="ev-sidebar" aria-label="Ectovox Settings navigation">
      <h2 class="ev-sidebar-title">Ectovox Settings</h2>

      <nav aria-label="Admin sections">
        <div v-for="group in NAV_GROUPS" :key="group.label" class="ev-nav-group">
          <div class="ev-nav-group-label">{{ group.label }}</div>
          <div class="ev-nav-list">
            <router-link
              v-for="item in group.items"
              :key="item.name"
              :to="item.to"
              class="ev-nav-item"
              :class="{ 'is-active': route.name === item.name }"
              :aria-current="route.name === item.name ? 'page' : undefined"
            >
              <i :class="item.icon" aria-hidden="true" />
              {{ item.label }}
            </router-link>
          </div>
        </div>
      </nav>

      <div class="ev-sidebar-footer">
        <button
          type="button"
          class="ev-nav-item"
          aria-haspopup="dialog"
          :aria-expanded="appearanceOpen ? 'true' : 'false'"
          @click="toggleAppearance"
        >
          <i class="fa-solid fa-circle-half-stroke" aria-hidden="true" />
          Appearance
        </button>
        <button type="button" class="ev-nav-item" @click="emit('signOut')">
          <i class="fa-solid fa-right-from-bracket" aria-hidden="true" />
          Sign out
        </button>
      </div>
    </aside>

    <main id="main-content" tabindex="-1" class="ev-main">
      <header class="pt-page-header">
        <div class="pt-page-title-row">
          <button
            ref="drawerTriggerRef"
            type="button"
            class="ev-mobile-toggle"
            aria-label="Open navigation menu"
            :aria-expanded="drawerOpen ? 'true' : 'false'"
            @click="drawerOpen = true"
          >
            <i class="fa-solid fa-bars" aria-hidden="true" />
          </button>
          <h1 class="pt-page-title">{{ activeItem.label }}</h1>
        </div>
        <p class="pt-page-desc">{{ activeItem.desc }}</p>
      </header>

      <router-view />
    </main>
  </div>
</template>

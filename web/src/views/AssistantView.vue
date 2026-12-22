<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { apiJson, type AssistantSettings, type ModelRecord } from '@/lib/api';
import EvDropdown from '@/components/EvDropdown.vue';
import EvSwitch from '@/components/EvSwitch.vue';

const form = ref<AssistantSettings>({
  site_name: '',
  author_name: '',
  system_prompt: '',
  refusal_message: '',
  guardrails_enabled: true,
  guardrail_model_id: '',
  enable_reasoning: true,
});
const models = ref<ModelRecord[]>([]);
const loaded = ref(false);
const status = ref('');
const statusKind = ref<'info' | 'error'>('info');

const modelOptions = computed(() => [
  { value: '', label: 'None (heuristics only)' },
  ...models.value.map((m) => ({ value: m.id, label: m.display_name })),
]);

function notify(msg: string, kind: 'info' | 'error' = 'info'): void {
  status.value = msg;
  statusKind.value = kind;
}

async function load(): Promise<void> {
  try {
    const [cfg, list] = await Promise.all([
      apiJson<AssistantSettings>('/admin/api/settings/assistant'),
      apiJson<ModelRecord[]>('/admin/api/models'),
    ]);
    form.value = cfg;
    models.value = list;
    loaded.value = true;
  } catch (err) {
    loaded.value = false;
    notify(err instanceof Error ? err.message : 'Failed to load assistant settings.', 'error');
  }
}

async function save(): Promise<void> {
  if (!loaded.value) return;
  try {
    form.value = await apiJson<AssistantSettings>('/admin/api/settings/assistant', {
      method: 'PUT',
      body: JSON.stringify(form.value),
    });
    notify('Saved assistant & guardrail settings.');
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to save settings.', 'error');
  }
}

onMounted(() => {
  void load();
});
</script>

<template>
  <div style="display: flex; flex-direction: column; gap: 1.25rem;">
    <div role="status" aria-live="polite" :class="status ? ['pt-banner', statusKind === 'error' ? 'is-error' : ''] : 'sr-only'">
      {{ status }}
    </div>

    <div class="pr-grid">
      <article class="pt-card pr-card">
        <h2 class="pr-card-title">Site Identity &amp; Prompt</h2>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <div>
            <label class="pt-field-label" for="as-site">Site name</label>
            <input id="as-site" v-model="form.site_name" class="pt-input" />
          </div>
          <div>
            <label class="pt-field-label" for="as-author">Author name</label>
            <input id="as-author" v-model="form.author_name" class="pt-input" />
          </div>
        </div>
        <div>
          <label class="pt-field-label" for="as-sys">System prompt template</label>
          <textarea id="as-sys" v-model="form.system_prompt" class="pt-textarea" />
        </div>
        <div>
          <label class="pt-field-label" for="as-refusal">Off-topic refusal message</label>
          <textarea id="as-refusal" v-model="form.refusal_message" class="pt-textarea" style="min-height: 72px;" />
        </div>
      </article>

      <article class="pt-card pr-card">
        <div class="pr-card-head">
          <h2 class="pr-card-title">Hybrid Guardrails</h2>
          <EvSwitch v-model="form.guardrails_enabled" label="Enable hybrid guardrails" />
        </div>
        <p class="pr-card-desc">Fast heuristic filter runs across all user messages first, followed by an optional classifier model before retrieval.</p>
        <div>
          <span id="as-cls-label" class="pt-field-label">Classifier model (from registry)</span>
          <EvDropdown v-model="form.guardrail_model_id" :options="modelOptions" labelled-by="as-cls-label" />
        </div>
        <div style="display: flex; align-items: center; justify-content: space-between; gap: 1rem; padding-top: 0.8rem; border-top: 1px solid var(--ev-accent-border);">
          <div>
            <div style="font-size: 0.9rem; font-weight: 600; color: var(--ev-contrast);">Enable reasoning / thinking</div>
            <div style="font-size: 0.8rem; color: var(--ev-contrast-2);">Passes <code>reasoning_effort</code> only for models marked as supporting it.</div>
          </div>
          <EvSwitch v-model="form.enable_reasoning" label="Enable reasoning" />
        </div>
        <div class="pr-actions" style="justify-content: flex-end;">
          <button type="button" class="pt-btn pt-btn-primary" :disabled="!loaded" @click="save">Save Changes</button>
        </div>
      </article>
    </div>
  </div>
</template>

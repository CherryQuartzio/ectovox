<script setup lang="ts">
import { onMounted, ref } from 'vue';
import {
  apiJson,
  type LlmProvider,
  type ModelRecord,
  type PublicModelsResponse,
} from '@/lib/api';
import EvDropdown from '@/components/EvDropdown.vue';
import EvSwitch from '@/components/EvSwitch.vue';

const PROVIDERS: Array<{ value: LlmProvider; label: string }> = [
  { value: 'openai', label: 'OpenAI-compatible' },
  { value: 'anthropic', label: 'Anthropic Messages' },
];

const models = ref<ModelRecord[]>([]);
const loaded = ref(false);
const preview = ref<PublicModelsResponse>({ default: null, models: [], model_details: [] });
const editing = ref<{
  id: string;
  display_name: string;
  model_id: string;
  provider: LlmProvider;
  base_url: string;
  api_key: string;
  clear_api_key: boolean;
  has_api_key: boolean;
  context_limit: number;
  reasoning_effort: string;
  supports_reasoning_effort: boolean;
  enabled: boolean;
  is_default: boolean;
  sort_order: number;
} | null>(null);
const status = ref('');
const statusKind = ref<'info' | 'error'>('info');

function notify(msg: string, kind: 'info' | 'error' = 'info'): void {
  status.value = msg;
  statusKind.value = kind;
}

async function load(): Promise<void> {
  try {
    const [list, pub] = await Promise.all([
      apiJson<ModelRecord[]>('/admin/api/models'),
      apiJson<PublicModelsResponse>('/chat/models'),
    ]);
    models.value = list;
    preview.value = pub;
    loaded.value = true;
  } catch (err) {
    loaded.value = false;
    notify(err instanceof Error ? err.message : 'Failed to load models.', 'error');
  }
}

function startAdd(): void {
  editing.value = {
    id: '',
    display_name: '',
    model_id: '',
    provider: 'openai',
    base_url: 'https://api.groq.com/openai/v1',
    api_key: '',
    clear_api_key: false,
    has_api_key: false,
    context_limit: 131072,
    reasoning_effort: '',
    supports_reasoning_effort: false,
    enabled: true,
    is_default: models.value.length === 0,
    sort_order: models.value.length,
  };
}

function startEdit(m: ModelRecord): void {
  editing.value = { ...m, api_key: '', clear_api_key: false };
}

async function saveModel(): Promise<void> {
  if (!editing.value) return;
  const e = editing.value;
  const payload = {
    id: e.id || undefined,
    display_name: e.display_name,
    model_id: e.model_id,
    provider: e.provider,
    base_url: e.base_url,
    api_key: e.clear_api_key ? '' : e.api_key !== '' ? e.api_key : undefined,
    context_limit: e.context_limit,
    reasoning_effort: e.reasoning_effort,
    supports_reasoning_effort: e.supports_reasoning_effort,
    enabled: e.enabled,
    is_default: e.is_default,
    sort_order: e.sort_order,
  };
  try {
    if (e.id) {
      await apiJson(`/admin/api/models/${e.id}`, {
        method: 'PUT',
        body: JSON.stringify(payload),
      });
    } else {
      await apiJson('/admin/api/models', {
        method: 'POST',
        body: JSON.stringify(payload),
      });
    }
    editing.value = null;
    await load();
    notify('Saved model configuration.');
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to save model.', 'error');
  }
}

async function deleteModel(m: ModelRecord): Promise<void> {
  if (!window.confirm(`Delete model "${m.display_name}"?`)) return;
  try {
    await apiJson<void>(`/admin/api/models/${m.id}`, { method: 'DELETE' });
    await load();
    notify(`Deleted "${m.display_name}".`);
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to delete model.', 'error');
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

    <div class="pt-card">
      <div class="pr-card-head">
        <div>
          <h2 class="pr-card-title">Frontend Model Registry</h2>
          <p class="pr-card-desc">Enabled models appear in the chat selector with their Display Name while routing to their own endpoint via <code>rig-core</code>.</p>
        </div>
        <button type="button" class="pt-btn pt-btn-primary" :disabled="!loaded" @click="startAdd">
          <i class="fa-solid fa-plus" aria-hidden="true" />
          Add Model
        </button>
      </div>

      <div v-if="editing" class="pt-card" style="background: var(--ev-base);">
        <h3 class="pr-card-title" style="font-size: 0.98rem;">{{ editing.id ? 'Edit model' : 'New model' }}</h3>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <div>
            <label class="pt-field-label" for="mdl-name">Display Name</label>
            <input id="mdl-name" v-model="editing.display_name" class="pt-input" placeholder="Llama 3.3 70B" />
          </div>
          <div>
            <label class="pt-field-label" for="mdl-id">Model ID</label>
            <input id="mdl-id" v-model="editing.model_id" class="pt-input font-mono-code" placeholder="llama-3.3-70b-versatile" />
          </div>
          <div>
            <span id="mdl-prov-lbl" class="pt-field-label">Provider</span>
            <EvDropdown v-model="editing.provider" :options="PROVIDERS" labelled-by="mdl-prov-lbl" />
          </div>
          <div>
            <label class="pt-field-label" for="mdl-url">Base URL (OpenAI-compat)</label>
            <input id="mdl-url" v-model="editing.base_url" class="pt-input font-mono-code" placeholder="https://api.groq.com/openai/v1" />
          </div>
          <div>
            <label class="pt-field-label" for="mdl-key">API Key {{ editing.has_api_key && !editing.clear_api_key ? '(saved)' : '' }}</label>
            <div style="display: flex; gap: 0.4rem;">
              <input id="mdl-key" v-model="editing.api_key" type="password" class="pt-input font-mono-code" :placeholder="editing.clear_api_key ? 'Will be cleared on save' : editing.has_api_key ? 'Leave blank to keep' : 'Paste key'" />
              <button v-if="editing.has_api_key" type="button" class="pt-btn pt-btn-xs" style="flex-shrink: 0;" @click="editing.clear_api_key = !editing.clear_api_key; editing.api_key = ''">
                {{ editing.clear_api_key ? 'Undo' : 'Clear' }}
              </button>
            </div>
          </div>
          <div>
            <label class="pt-field-label" for="mdl-ctx">Context Limit (tokens)</label>
            <input id="mdl-ctx" v-model.number="editing.context_limit" type="number" min="512" class="pt-input font-mono-code" />
          </div>
          <div>
            <label class="pt-field-label" for="mdl-eff">Reasoning effort (optional)</label>
            <input id="mdl-eff" v-model="editing.reasoning_effort" class="pt-input font-mono-code" placeholder="low / medium / high" />
          </div>
        </div>
        <div style="display: flex; align-items: center; gap: 1.5rem; flex-wrap: wrap;">
          <label class="ev-check"><EvSwitch v-model="editing.enabled" label="Enabled" /> Enabled</label>
          <label class="ev-check"><EvSwitch v-model="editing.is_default" label="Default model" /> Set as default</label>
          <label class="ev-check"><EvSwitch v-model="editing.supports_reasoning_effort" label="Supports reasoning_effort parameter" /> Supports <code>reasoning_effort</code></label>
        </div>
        <div style="display: flex; gap: 0.5rem; justify-content: flex-end;">
          <button type="button" class="pt-btn" @click="editing = null">Cancel</button>
          <button type="button" class="pt-btn pt-btn-primary" @click="saveModel">Save Model</button>
        </div>
      </div>

      <div v-if="models.length" class="pr-table-wrap">
        <table class="pr-table">
          <thead>
            <tr>
              <th scope="col">Display Name</th>
              <th scope="col">Model ID</th>
              <th scope="col">Provider &amp; Endpoint</th>
              <th scope="col">Context</th>
              <th scope="col">Status</th>
              <th scope="col" style="text-align: right;">Actions</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="m in models" :key="m.id">
              <td style="font-weight: 600;">
                {{ m.display_name }}
                <span v-if="m.is_default" class="pr-badge is-linked" style="margin-left: 0.35rem;">Default</span>
              </td>
              <td><code>{{ m.model_id }}</code></td>
              <td>
                <span class="pr-badge">{{ m.provider === 'anthropic' ? 'Anthropic' : 'OpenAI' }}</span>
                <span class="font-mono-code" style="font-size: 0.78rem; color: var(--ev-contrast-2); margin-left: 0.35rem;">
                  {{ m.base_url || 'api.anthropic.com' }}
                </span>
              </td>
              <td class="font-mono-code">{{ Math.round(m.context_limit / 1000) }}k</td>
              <td>
                <span class="pr-badge" :class="m.enabled ? 'is-ok' : ''">{{ m.enabled ? 'Enabled' : 'Disabled' }}</span>
              </td>
              <td style="text-align: right; white-space: nowrap;">
                <button type="button" class="pt-btn pt-btn-xs" @click="startEdit(m)">Edit</button>
                <button type="button" class="pt-btn pt-btn-xs pt-btn-danger-outline" style="margin-left: 0.3rem;" @click="deleteModel(m)">Delete</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <p v-else class="pr-card-desc">No models configured yet. Click <strong>Add Model</strong> to create one.</p>
    </div>

    <div class="pt-card">
      <div class="pr-card-head">
        <h3 class="pr-card-title" style="font-size: 0.98rem;">Public <code>GET /chat/models</code> preview</h3>
        <span class="pr-badge">API keys never exposed</span>
      </div>
      <pre class="font-mono-code" style="margin: 0; padding: 0.85rem; border-radius: var(--ev-radius); background: var(--ev-base); border: 1px solid var(--ev-accent-border); font-size: 0.8rem; overflow-x: auto;">{{ JSON.stringify(preview, null, 2) }}</pre>
    </div>
  </div>
</template>

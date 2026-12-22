<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { apiJson, type EmbeddingSettings } from '@/lib/api';
import EvDropdown from '@/components/EvDropdown.vue';

const PRESETS = [
  { value: 'google/embeddinggemma-300m', label: 'google/embeddinggemma-300m (ONNX · 768d)' },
  { value: 'google/embeddinggemma-300m-q4', label: 'google/embeddinggemma-300m-q4 (Q4 · 768d)' },
  { value: 'Qwen/Qwen3-Embedding-0.6B', label: 'Qwen/Qwen3-Embedding-0.6B (candle · 1024d)' },
  { value: 'BAAI/bge-m3', label: 'BAAI/bge-m3 (ONNX · 1024d)' },
];

const POOLING = [
  { value: 'mean', label: 'Mean pooling' },
  { value: 'cls', label: 'CLS token' },
];

const form = ref<EmbeddingSettings>({
  backend: 'preset',
  model_id: 'google/embeddinggemma-300m',
  onnx_file: 'onnx/model_quantized.onnx',
  pooling: 'mean',
  remote_base_url: '',
  truncate_dim: 0,
  query_prompt: 'task: search result | query: ',
  document_prompt: 'title: none | text: ',
  cpu_threads: 4,
});
const loaded = ref(false);
const hfToken = ref('');
const apiKey = ref('');
const status = ref('');
const statusKind = ref<'info' | 'error'>('info');

function notify(msg: string, kind: 'info' | 'error' = 'info'): void {
  status.value = msg;
  statusKind.value = kind;
}

function selectBackend(next: 'preset' | 'hf_onnx' | 'remote'): void {
  form.value.backend = next;
  if (next === 'preset' && !PRESETS.some((p) => p.value === form.value.model_id)) {
    form.value.model_id = PRESETS[0].value;
  }
}

async function load(): Promise<void> {
  try {
    form.value = await apiJson<EmbeddingSettings>('/admin/api/settings/embedding');
    loaded.value = true;
  } catch (err) {
    loaded.value = false;
    notify(err instanceof Error ? err.message : 'Failed to load embedding settings.', 'error');
  }
}

async function save(): Promise<void> {
  if (!loaded.value) return;
  const payload = {
    ...form.value,
    hf_token: hfToken.value !== '' ? hfToken.value : undefined,
    api_key: apiKey.value !== '' ? apiKey.value : undefined,
  };
  try {
    form.value = await apiJson<EmbeddingSettings>('/admin/api/settings/embedding', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
    hfToken.value = '';
    apiKey.value = '';
    notify('Saved embedding settings and queued a background index rebuild.');
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to save embedding settings.', 'error');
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

    <div class="pt-banner is-warning">
      <strong>Automatic rebuild on save:</strong> Changing the embedding model or dimension queues a background rebuild into <code>sqlite-vec</code>. Ectovox keeps serving the previous index (falling back to FTS5 keyword search if needed) until the new vectors commit.
    </div>

    <div class="pt-card">
      <div>
        <span class="pt-field-label">Embedding backend</span>
        <div class="pt-tablist" role="radiogroup" aria-label="Embedding backend">
          <button type="button" role="radio" :aria-checked="form.backend === 'preset'" class="pt-tab-btn" :class="{ 'is-active': form.backend === 'preset' }" @click="selectBackend('preset')">Preset (fastembed)</button>
          <button type="button" role="radio" :aria-checked="form.backend === 'hf_onnx'" class="pt-tab-btn" :class="{ 'is-active': form.backend === 'hf_onnx' }" @click="selectBackend('hf_onnx')">Hugging Face ONNX</button>
          <button type="button" role="radio" :aria-checked="form.backend === 'remote'" class="pt-tab-btn" :class="{ 'is-active': form.backend === 'remote' }" @click="selectBackend('remote')">External API</button>
        </div>
      </div>

      <div v-if="form.backend === 'preset'" class="grid grid-cols-1 md:grid-cols-2 gap-4">
        <div>
          <span id="emb-preset-lbl" class="pt-field-label">Curated model</span>
          <EvDropdown v-model="form.model_id" :options="PRESETS" labelled-by="emb-preset-lbl" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-dim">Matryoshka truncation dim (0 = native)</label>
          <input id="emb-dim" v-model.number="form.truncate_dim" type="number" min="0" class="pt-input font-mono-code" />
        </div>
      </div>

      <div v-else-if="form.backend === 'hf_onnx'" class="grid grid-cols-1 md:grid-cols-2 gap-4">
        <div>
          <label class="pt-field-label" for="emb-hf-repo">Hugging Face Repo ID (ONNX)</label>
          <input id="emb-hf-repo" v-model="form.model_id" class="pt-input font-mono-code" placeholder="onnx-community/embeddinggemma-2-ONNX" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-hf-token">HF Token {{ form.has_hf_token ? '(saved)' : '(optional)' }}</label>
          <input id="emb-hf-token" v-model="hfToken" type="password" class="pt-input font-mono-code" :placeholder="form.has_hf_token ? 'Leave blank to keep' : 'hf_...'" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-hf-file">ONNX file path inside repo</label>
          <input id="emb-hf-file" v-model="form.onnx_file" class="pt-input font-mono-code" />
        </div>
        <div>
          <span id="emb-pool-lbl" class="pt-field-label">Pooling strategy</span>
          <EvDropdown v-model="form.pooling" :options="POOLING" labelled-by="emb-pool-lbl" />
        </div>
      </div>

      <div v-else class="grid grid-cols-1 md:grid-cols-3 gap-4">
        <div>
          <label class="pt-field-label" for="emb-rem-url">OpenAI-compatible Base URL</label>
          <input id="emb-rem-url" v-model="form.remote_base_url" class="pt-input font-mono-code" placeholder="http://ollama:11434/v1" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-rem-model">Model ID</label>
          <input id="emb-rem-model" v-model="form.model_id" class="pt-input font-mono-code" placeholder="nomic-embed-text" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-rem-key">API Key {{ form.has_api_key ? '(saved)' : '(optional)' }}</label>
          <input id="emb-rem-key" v-model="apiKey" type="password" class="pt-input font-mono-code" :placeholder="form.has_api_key ? 'Leave blank to keep' : 'sk-...'" />
        </div>
      </div>

      <div class="grid grid-cols-1 md:grid-cols-3 gap-4" style="padding-top: 0.85rem; border-top: 1px solid var(--ev-accent-border);">
        <div>
          <label class="pt-field-label" for="emb-q">Query prompt prefix</label>
          <input id="emb-q" v-model="form.query_prompt" class="pt-input font-mono-code" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-d">Document prompt prefix</label>
          <input id="emb-d" v-model="form.document_prompt" class="pt-input font-mono-code" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-threads">CPU threads</label>
          <input id="emb-threads" v-model.number="form.cpu_threads" type="number" min="1" max="64" class="pt-input font-mono-code" />
        </div>
      </div>

      <div style="display: flex; align-items: center; justify-content: space-between; gap: 1rem; flex-wrap: wrap; padding-top: 0.85rem; border-top: 1px solid var(--ev-accent-border);">
        <span style="font-size: 0.8rem; color: var(--ev-contrast-2);">Cache: <code>/data/models</code></span>
        <button type="button" class="pt-btn pt-btn-primary" :disabled="!loaded" @click="save">Save Settings</button>
      </div>
    </div>
  </div>
</template>

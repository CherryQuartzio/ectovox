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
  { value: 'last', label: 'Last token (decoder models)' },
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
const hfToken = ref('');
const apiKey = ref('');
const status = ref('');

async function load(): Promise<void> {
  form.value = await apiJson<EmbeddingSettings>('/admin/api/settings/embedding');
}

async function save(): Promise<void> {
  const payload = {
    ...form.value,
    hf_token: hfToken.value !== '' ? hfToken.value : undefined,
    api_key: apiKey.value !== '' ? apiKey.value : undefined,
  };
  form.value = await apiJson<EmbeddingSettings>('/admin/api/settings/embedding', {
    method: 'PUT',
    body: JSON.stringify(payload),
  });
  hfToken.value = '';
  apiKey.value = '';
  status.value = 'Saved embedding settings.';
}

onMounted(() => {
  void load();
});
</script>

<template>
  <div style="display: flex; flex-direction: column; gap: 1.25rem;">
    <div v-if="status" class="pt-banner" aria-live="polite">{{ status }}</div>

    <div class="pt-banner is-warning">
      <strong>Re-index required on change:</strong> Switching the embedding model or dimension invalidates existing vectors in <code>sqlite-vec</code>. Ectovox downloads the new model into <code>/data/models</code> and builds a fresh index before swapping live traffic.
    </div>

    <div class="pt-card">
      <div>
        <span class="pt-field-label">Embedding backend</span>
        <div class="pt-tablist" role="tablist" aria-label="Embedding backend">
          <button type="button" class="pt-tab-btn" :class="{ 'is-active': form.backend === 'preset' }" @click="form.backend = 'preset'">Preset (fastembed)</button>
          <button type="button" class="pt-tab-btn" :class="{ 'is-active': form.backend === 'hf_onnx' }" @click="form.backend = 'hf_onnx'">Hugging Face ONNX</button>
          <button type="button" class="pt-tab-btn" :class="{ 'is-active': form.backend === 'remote' }" @click="form.backend = 'remote'">External API</button>
        </div>
      </div>

      <div v-if="form.backend === 'preset'" class="grid grid-cols-1 md:grid-cols-2 gap-4">
        <div>
          <span class="pt-field-label">Curated model</span>
          <EvDropdown v-model="form.model_id" :options="PRESETS" label="Curated embedding model" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-dim">Matryoshka truncation dim (0 = native)</label>
          <input id="emb-dim" v-model.number="form.truncate_dim" type="number" class="pt-input font-mono-code" />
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
          <span class="pt-field-label">Pooling strategy</span>
          <EvDropdown v-model="form.pooling" :options="POOLING" label="Pooling strategy" />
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

      <div class="grid grid-cols-1 md:grid-cols-2 gap-4" style="padding-top: 0.85rem; border-top: 1px solid var(--ev-accent-border);">
        <div>
          <label class="pt-field-label" for="emb-q">Query prompt prefix</label>
          <input id="emb-q" v-model="form.query_prompt" class="pt-input font-mono-code" />
        </div>
        <div>
          <label class="pt-field-label" for="emb-d">Document prompt prefix</label>
          <input id="emb-d" v-model="form.document_prompt" class="pt-input font-mono-code" />
        </div>
      </div>

      <div style="display: flex; align-items: center; justify-content: space-between; gap: 1rem; flex-wrap: wrap; padding-top: 0.85rem; border-top: 1px solid var(--ev-accent-border);">
        <span style="font-size: 0.8rem; color: var(--ev-contrast-2);">Cache: <code>/data/models</code> &middot; {{ form.cpu_threads }} CPU threads</span>
        <button type="button" class="pt-btn pt-btn-primary" @click="save">Save Settings</button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref, watch } from 'vue';
import { apiJson, type IndexedDocumentRow, type IndexSettings } from '@/lib/api';

const form = ref<IndexSettings>({
  chunk_size: 500,
  chunk_overlap: 80,
  top_k: 6,
  hybrid_search: true,
  refresh_minutes: 60,
});
const docs = ref<IndexedDocumentRow[]>([]);
const loaded = ref(false);
const filterText = ref('');
const status = ref('');
const statusKind = ref<'info' | 'error'>('info');

async function loadDocs(): Promise<void> {
  try {
    const qs = filterText.value.trim() ? `?q=${encodeURIComponent(filterText.value.trim())}` : '';
    docs.value = await apiJson<IndexedDocumentRow[]>(`/admin/api/index/documents${qs}`);
  } catch (err) {
    statusKind.value = 'error';
    status.value = err instanceof Error ? err.message : 'Failed to load indexed documents.';
  }
}

async function load(): Promise<void> {
  try {
    form.value = await apiJson<IndexSettings>('/admin/api/settings/index');
    loaded.value = true;
    await loadDocs();
  } catch (err) {
    loaded.value = false;
    statusKind.value = 'error';
    status.value = err instanceof Error ? err.message : 'Failed to load indexing settings.';
  }
}

async function save(): Promise<void> {
  if (!loaded.value) return;
  try {
    form.value = await apiJson<IndexSettings>('/admin/api/settings/index', {
      method: 'PUT',
      body: JSON.stringify(form.value),
    });
    statusKind.value = 'info';
    status.value = 'Saved indexing parameters. Click Rebuild Now to apply new chunk size or overlap to existing documents.';
  } catch (err) {
    statusKind.value = 'error';
    status.value = err instanceof Error ? err.message : 'Failed to save indexing parameters.';
  }
}

async function rebuild(): Promise<void> {
  try {
    await apiJson<void>('/admin/api/index/rebuild', { method: 'POST' });
    statusKind.value = 'info';
    status.value = 'Queued immediate index rebuild.';
  } catch (err) {
    statusKind.value = 'error';
    status.value = err instanceof Error ? err.message : 'Failed to trigger rebuild.';
  }
}

let timer: number | undefined;
watch(filterText, () => {
  window.clearTimeout(timer);
  timer = window.setTimeout(() => void loadDocs(), 200);
});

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
        <h2 class="pr-card-title">Chunking, Retrieval &amp; Refresh</h2>
        <button type="button" class="pt-btn" @click="rebuild">
          <i class="fa-solid fa-rotate" aria-hidden="true" />
          Rebuild Now
        </button>
      </div>

      <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
        <div>
          <label class="pt-field-label" for="ix-size">Chunk size (tokens)</label>
          <input id="ix-size" v-model.number="form.chunk_size" type="number" class="pt-input font-mono-code" />
        </div>
        <div>
          <label class="pt-field-label" for="ix-ov">Overlap (tokens)</label>
          <input id="ix-ov" v-model.number="form.chunk_overlap" type="number" class="pt-input font-mono-code" />
        </div>
        <div>
          <label class="pt-field-label" for="ix-k">Top-K chunks</label>
          <input id="ix-k" v-model.number="form.top_k" type="number" class="pt-input font-mono-code" />
        </div>
        <div>
          <label class="pt-field-label" for="ix-int">Auto-refresh (min)</label>
          <input id="ix-int" v-model.number="form.refresh_minutes" type="number" class="pt-input font-mono-code" />
        </div>
      </div>

      <div style="display: flex; align-items: center; justify-content: space-between; gap: 1rem; flex-wrap: wrap; padding-top: 0.8rem; border-top: 1px solid var(--ev-accent-border);">
        <label class="ev-check">
          <input v-model="form.hybrid_search" type="checkbox" />
          Hybrid search (<code>sqlite-vec</code> + <code>FTS5</code> via RRF)
        </label>
        <button type="button" class="pt-btn pt-btn-primary" :disabled="!loaded" @click="save">Save</button>
      </div>
    </div>

    <div class="pt-card">
      <div class="pr-card-head">
        <h3 class="pr-card-title" style="font-size: 0.98rem;">Indexed Documents</h3>
        <input
          v-model="filterText"
          class="pt-input pt-input-compact"
          style="max-width: 240px;"
          placeholder="Filter by title or tag…"
          aria-label="Filter indexed documents"
        />
      </div>

      <div v-if="docs.length" class="pr-table-wrap">
        <table class="pr-table">
          <thead>
            <tr>
              <th scope="col">Title</th>
              <th scope="col">Tags</th>
              <th scope="col">Chunks</th>
              <th scope="col" style="text-align: right;">Status</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="d in docs" :key="d.id">
              <td>{{ d.title }}</td>
              <td>
                <code v-for="tag in d.tags" :key="tag" style="margin-right: 0.25rem;">{{ tag }}</code>
              </td>
              <td class="font-mono-code">{{ d.chunk_count }}</td>
              <td style="text-align: right;">
                <span class="pr-badge is-ok">{{ d.status }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <p v-else class="pr-card-desc">No documents indexed yet. Configure a source and click <strong>Rebuild Now</strong>.</p>
    </div>
  </div>
</template>

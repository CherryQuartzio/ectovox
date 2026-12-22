<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { apiJson, type IndexSettings } from '@/lib/api';

const form = ref<IndexSettings>({
  chunk_size: 500,
  chunk_overlap: 80,
  top_k: 6,
  hybrid_search: true,
  refresh_minutes: 60,
});
const filterText = ref('');
const status = ref('');

async function load(): Promise<void> {
  form.value = await apiJson<IndexSettings>('/admin/api/settings/index');
}

async function save(): Promise<void> {
  form.value = await apiJson<IndexSettings>('/admin/api/settings/index', {
    method: 'PUT',
    body: JSON.stringify(form.value),
  });
  status.value = 'Saved indexing parameters.';
}

onMounted(() => {
  void load();
});
</script>

<template>
  <div style="display: flex; flex-direction: column; gap: 1.25rem;">
    <div v-if="status" class="pt-banner" aria-live="polite">{{ status }}</div>

    <div class="pt-card">
      <div class="pr-card-head">
        <h2 class="pr-card-title">Chunking, Retrieval &amp; Refresh</h2>
        <button type="button" class="pt-btn" @click="status = 'Rebuild action will connect in Phase 3.'">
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
        <button type="button" class="pt-btn pt-btn-primary" @click="save">Save</button>
      </div>
    </div>

    <div class="pt-card">
      <div class="pr-card-head">
        <h3 class="pr-card-title" style="font-size: 0.98rem;">Indexed Documents Preview</h3>
        <input
          v-model="filterText"
          class="pt-input pt-input-compact"
          style="max-width: 240px;"
          placeholder="Filter by title or tag…"
          aria-label="Filter indexed documents"
        />
      </div>
      <p class="pr-card-desc">No documents indexed yet. Documents will appear here after the Phase 3 indexer runs.</p>
    </div>
  </div>
</template>

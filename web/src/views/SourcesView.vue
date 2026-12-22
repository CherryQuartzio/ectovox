<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { apiJson, type SourceKind, type SourceRecord } from '@/lib/api';
import EvDropdown from '@/components/EvDropdown.vue';
import EvSwitch from '@/components/EvSwitch.vue';
import EvTagChips from '@/components/EvTagChips.vue';

interface EditableSource extends SourceRecord {
  api_key_draft: string;
  clear_api_key: boolean;
}

const FETCH_MODES = [
  { value: 'http', label: 'HTTP URL (contentIndex.json)' },
  { value: 'local', label: 'Local directory (/data/quartz)' },
];

const sources = ref<EditableSource[]>([]);
const loaded = ref(false);
const status = ref('');
const statusKind = ref<'info' | 'error'>('info');

function notify(msg: string, kind: 'info' | 'error' = 'info'): void {
  status.value = msg;
  statusKind.value = kind;
}

async function load(): Promise<void> {
  try {
    const rows = await apiJson<SourceRecord[]>('/admin/api/sources');
    sources.value = rows.map((r) => ({ ...r, api_key_draft: '', clear_api_key: false }));
    loaded.value = true;
  } catch (err) {
    loaded.value = false;
    notify(err instanceof Error ? err.message : 'Failed to load sources.', 'error');
  }
}

function addDraft(kind: SourceKind): void {
  sources.value.push({
    id: '',
    name: kind === 'ghost' ? 'New Ghost Site' : 'New Quartz Site',
    kind,
    enabled: true,
    location: '',
    public_base_url: '',
    fetch_mode: 'http',
    has_api_key: false,
    tag_mode: 'exclude',
    tags: kind === 'ghost' ? ['#no-ai'] : [],
    skip_index_pages: true,
    ignore_encrypted: true,
    last_sync_at: null,
    last_indexed_count: 0,
    last_excluded_count: 0,
    last_error: null,
    api_key_draft: '',
    clear_api_key: false,
  });
}

async function saveSource(src: EditableSource): Promise<void> {
  const payload = {
    name: src.name,
    kind: src.kind,
    enabled: src.enabled,
    location: src.location,
    public_base_url: src.public_base_url,
    fetch_mode: src.fetch_mode,
    api_key: src.clear_api_key ? '' : src.api_key_draft !== '' ? src.api_key_draft : undefined,
    tag_mode: src.tag_mode,
    tags: src.tags,
    skip_index_pages: src.skip_index_pages,
    ignore_encrypted: src.ignore_encrypted,
  };
  try {
    const saved = src.id
      ? await apiJson<SourceRecord>(`/admin/api/sources/${src.id}`, {
          method: 'PUT',
          body: JSON.stringify(payload),
        })
      : await apiJson<SourceRecord>('/admin/api/sources', {
          method: 'POST',
          body: JSON.stringify(payload),
        });
    Object.assign(src, saved, { api_key_draft: '', clear_api_key: false });
    notify(`Saved source "${saved.name}".`);
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to save source.', 'error');
  }
}

async function testSource(src: EditableSource): Promise<void> {
  if (!src.id) {
    notify('Save the source before testing.', 'error');
    return;
  }
  try {
    const res = await apiJson<{ ok: boolean; indexed: number; excluded: number }>(
      `/admin/api/sources/${src.id}/test`,
      { method: 'POST' },
    );
    notify(`Connection OK for "${src.name}": ${res.indexed} indexable, ${res.excluded} excluded.`);
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Connection test failed.', 'error');
  }
}

async function deleteSource(src: EditableSource, idx: number): Promise<void> {
  if (!src.id) {
    sources.value.splice(idx, 1);
    return;
  }
  if (!window.confirm(`Delete source "${src.name}"?`)) return;
  try {
    await apiJson<void>(`/admin/api/sources/${src.id}`, { method: 'DELETE' });
    sources.value.splice(idx, 1);
    notify(`Deleted source "${src.name}".`);
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to delete source.', 'error');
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

    <div v-if="sources.length" class="pr-grid">
      <article v-for="(src, idx) in sources" :key="src.id || `draft-${idx}`" class="pt-card pr-card">
        <div class="pr-card-head">
          <div style="display: flex; align-items: center; gap: 0.55rem; flex-wrap: wrap;">
            <input v-model="src.name" class="pt-input pt-input-compact" style="width: auto; min-width: 150px; font-weight: 600;" aria-label="Source name" />
            <span class="pr-badge is-linked">{{ src.kind === 'ghost' ? 'Ghost CMS' : 'Quartz' }}</span>
          </div>
          <EvSwitch v-model="src.enabled" :label="`Enable ${src.name}`" />
        </div>

        <div v-if="src.last_error" class="pt-banner is-error" style="font-size: 0.82rem;">
          Last sync error: {{ src.last_error }}
        </div>

        <div v-if="src.kind === 'ghost'" class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <div>
            <label class="pt-field-label" :for="`src-url-${idx}`">Ghost API URL</label>
            <input :id="`src-url-${idx}`" v-model="src.location" class="pt-input font-mono-code" placeholder="https://example.com" />
          </div>
          <div>
            <label class="pt-field-label" :for="`src-key-${idx}`">Content API Key {{ src.has_api_key && !src.clear_api_key ? '(saved)' : '' }}</label>
            <div style="display: flex; gap: 0.4rem;">
              <input :id="`src-key-${idx}`" v-model="src.api_key_draft" type="password" class="pt-input font-mono-code" :placeholder="src.clear_api_key ? 'Will be cleared on save' : src.has_api_key ? 'Leave blank to keep' : 'Paste key'" />
              <button v-if="src.has_api_key" type="button" class="pt-btn pt-btn-xs" style="flex-shrink: 0;" @click="src.clear_api_key = !src.clear_api_key; src.api_key_draft = ''">
                {{ src.clear_api_key ? 'Undo' : 'Clear' }}
              </button>
            </div>
          </div>
        </div>

        <template v-else>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div>
              <span :id="`src-mode-lbl-${idx}`" class="pt-field-label">Fetch mode</span>
              <EvDropdown v-model="src.fetch_mode" :options="FETCH_MODES" :labelled-by="`src-mode-lbl-${idx}`" />
            </div>
            <div>
              <label class="pt-field-label" :for="`src-loc-${idx}`">Site URL or local path</label>
              <input :id="`src-loc-${idx}`" v-model="src.location" class="pt-input font-mono-code" placeholder="https://notes.example.com" />
            </div>
            <div class="sm:col-span-2">
              <label class="pt-field-label" :for="`src-pub-${idx}`">Public base URL for citations (optional)</label>
              <input :id="`src-pub-${idx}`" v-model="src.public_base_url" class="pt-input font-mono-code" placeholder="https://notes.example.com" />
            </div>
          </div>

          <div style="display: flex; flex-wrap: wrap; gap: 0.5rem 1.15rem;">
            <label class="ev-check"><input v-model="src.skip_index_pages" type="checkbox" /> Skip index pages (<code>tags/index</code>)</label>
            <label class="ev-check"><input v-model="src.ignore_encrypted" type="checkbox" /> Ignore <code>encryptedContentIndex.json</code></label>
          </div>
        </template>

        <div style="padding-top: 0.75rem; border-top: 1px solid var(--ev-accent-border);">
          <EvTagChips v-model:mode="src.tag_mode" v-model:tags="src.tags" />
        </div>

        <div style="padding-top: 0.7rem; border-top: 1px solid var(--ev-accent-border); display: flex; align-items: center; justify-content: space-between; gap: 0.5rem; flex-wrap: wrap; margin-top: auto;">
          <div style="display: flex; gap: 0.45rem;">
            <button type="button" class="pt-btn pt-btn-xs" @click="testSource(src)">Test</button>
            <button type="button" class="pt-btn pt-btn-xs pt-btn-danger-outline" @click="deleteSource(src, idx)">Delete</button>
          </div>
          <button type="button" class="pt-btn pt-btn-primary pt-btn-xs" @click="saveSource(src)">Save</button>
        </div>
      </article>
    </div>

    <div class="pt-card" style="flex-direction: row; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 1rem;">
      <div>
        <div style="font-size: 0.98rem; font-weight: 600; color: var(--ev-contrast);">Add a content source</div>
        <p class="pr-card-desc">Combine multiple Ghost blogs and Quartz static sites into one searchable index.</p>
      </div>
      <div style="display: flex; gap: 0.6rem; flex-wrap: wrap;">
        <button type="button" class="pt-btn" :disabled="!loaded" @click="addDraft('ghost')">
          <i class="fa-solid fa-plus" aria-hidden="true" /> Ghost Source
        </button>
        <button type="button" class="pt-btn" :disabled="!loaded" @click="addDraft('quartz')">
          <i class="fa-solid fa-plus" aria-hidden="true" /> Quartz Source
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue';
import {
  apiJson,
  type AccessSettings,
  type EmbeddingSettings,
  type ModelRecord,
  type SourceRecord,
} from '@/lib/api';

const sources = ref<SourceRecord[]>([]);
const models = ref<ModelRecord[]>([]);
const embedding = ref<EmbeddingSettings | null>(null);
const access = ref<AccessSettings | null>(null);
const statusMsg = ref('');

function formatCount(n: number): string {
  return n.toLocaleString();
}

async function load(): Promise<void> {
  const [srcRes, modRes, embRes, accRes] = await Promise.all([
    apiJson<SourceRecord[]>('/admin/api/sources').catch(() => []),
    apiJson<ModelRecord[]>('/admin/api/models').catch(() => []),
    apiJson<EmbeddingSettings>('/admin/api/settings/embedding').catch(() => null),
    apiJson<AccessSettings>('/admin/api/settings/access').catch(() => null),
  ]);
  sources.value = srcRes;
  models.value = modRes;
  embedding.value = embRes;
  access.value = accRes;
}

const totalIndexed = () => sources.value.reduce((s, r) => s + r.last_indexed_count, 0);
const totalExcluded = () => sources.value.reduce((s, r) => s + r.last_excluded_count, 0);
const enabledSources = () => sources.value.filter((s) => s.enabled).length;
const enabledModels = () => models.value.filter((m) => m.enabled);
const defaultModel = () => enabledModels().find((m) => m.is_default) || enabledModels()[0];

function triggerRebuild(): void {
  statusMsg.value = 'Index rebuild endpoint will be active once Phase 3 (embeddings & sqlite-vec) is wired.';
}

onMounted(() => {
  void load();
});
</script>

<template>
  <div style="display: flex; flex-direction: column; gap: 1.25rem;">
    <div v-if="statusMsg" class="pt-banner" aria-live="polite">{{ statusMsg }}</div>

    <!-- Indexing Statistics Hero Card -->
    <section class="pt-card" style="gap: 1rem; padding: 1.15rem 1.25rem;" aria-labelledby="stats-heading">
      <div style="display: flex; align-items: flex-start; justify-content: space-between; gap: 1rem; flex-wrap: wrap;">
        <div>
          <div style="display: flex; align-items: center; gap: 0.6rem; flex-wrap: wrap;">
            <h2 id="stats-heading" class="pr-card-title">Indexing Statistics</h2>
            <span class="pr-badge" :class="totalIndexed() > 0 ? 'is-ok' : ''">
              {{ totalIndexed() > 0 ? 'Ready' : 'Not indexed' }}
            </span>
          </div>
          <p style="margin: 0.2rem 0 0; font-size: 0.82rem; color: var(--ev-contrast-2);">
            <code>/data/ectovox.db</code> &middot; Hybrid <code>sqlite-vec</code> + <code>FTS5</code>
          </p>
        </div>
        <button type="button" class="pt-btn pt-btn-primary" @click="triggerRebuild">
          <i class="fa-solid fa-rotate" aria-hidden="true" />
          Rebuild Index
        </button>
      </div>

      <div class="ev-stats-grid">
        <div class="ev-stat-tile">
          <span class="ev-stat-label">Indexed Documents</span>
          <span class="ev-stat-value">{{ formatCount(totalIndexed()) }}</span>
          <span class="ev-stat-sub">{{ enabledSources() }} active sources</span>
        </div>
        <div class="ev-stat-tile">
          <span class="ev-stat-label">Total Chunks</span>
          <span class="ev-stat-value">0</span>
          <span class="ev-stat-sub">Ready for Phase 3 indexer</span>
        </div>
        <div class="ev-stat-tile">
          <span class="ev-stat-label">Excluded by Tags</span>
          <span class="ev-stat-value">{{ formatCount(totalExcluded()) }}</span>
          <span class="ev-stat-sub">Per-source rules</span>
        </div>
        <div class="ev-stat-tile">
          <span class="ev-stat-label">Last Sync</span>
          <span class="ev-stat-value">—</span>
          <span class="ev-stat-sub">No sync completed yet</span>
        </div>
      </div>
    </section>

    <div class="pr-grid">
      <section class="pt-card pr-card">
        <div class="pr-card-head">
          <h2 class="pr-card-title">Content Sources</h2>
          <span class="pr-badge is-linked">{{ enabledSources() }} active</span>
        </div>
        <p class="pr-card-desc">Ghost CMS and Quartz static site ingestion pipelines.</p>
        <dl class="pr-meta-dl">
          <div class="pr-meta-row">
            <dt>Configured</dt>
            <dd>{{ sources.length }} {{ sources.length === 1 ? 'source' : 'sources' }}</dd>
          </div>
          <div class="pr-meta-row">
            <dt>Ghost / Quartz</dt>
            <dd>
              {{ sources.filter((s) => s.kind === 'ghost').length }} Ghost &middot;
              {{ sources.filter((s) => s.kind === 'quartz').length }} Quartz
            </dd>
          </div>
        </dl>
        <div class="pr-actions">
          <router-link to="/sources" class="pt-btn pt-btn-primary">Configure Sources</router-link>
        </div>
      </section>

      <section class="pt-card pr-card">
        <div class="pr-card-head">
          <h2 class="pr-card-title">Embedding Model</h2>
          <span class="pr-badge is-linked">{{ embedding?.backend || 'preset' }}</span>
        </div>
        <p class="pr-card-desc">Runtime model pulled from Hugging Face into volume cache.</p>
        <dl class="pr-meta-dl">
          <div class="pr-meta-row">
            <dt>Model ID</dt>
            <dd><code>{{ embedding?.model_id || 'google/embeddinggemma-300m' }}</code></dd>
          </div>
          <div class="pr-meta-row">
            <dt>CPU Threads</dt>
            <dd>{{ embedding?.cpu_threads ?? 4 }}</dd>
          </div>
        </dl>
        <div class="pr-actions">
          <router-link to="/embeddings" class="pt-btn pt-btn-primary">Change Model</router-link>
        </div>
      </section>

      <section class="pt-card pr-card">
        <div class="pr-card-head">
          <h2 class="pr-card-title">LLM Models</h2>
          <span class="pr-badge is-linked">{{ enabledModels().length }} enabled</span>
        </div>
        <p class="pr-card-desc">Display names and custom endpoints exposed via <code>GET /chat/models</code>.</p>
        <dl class="pr-meta-dl">
          <div class="pr-meta-row">
            <dt>Default</dt>
            <dd>{{ defaultModel()?.display_name || 'None configured' }}</dd>
          </div>
          <div class="pr-meta-row">
            <dt>Total Registry</dt>
            <dd>{{ models.length }} {{ models.length === 1 ? 'model' : 'models' }}</dd>
          </div>
        </dl>
        <div class="pr-actions">
          <router-link to="/models" class="pt-btn pt-btn-primary">Open Registry</router-link>
        </div>
      </section>

      <section class="pt-card pr-card">
        <div class="pr-card-head">
          <h2 class="pr-card-title">Usage &amp; Guardrails</h2>
          <span class="pr-badge">Configured</span>
        </div>
        <p class="pr-card-desc">Daily token budget, rate limits, and topic classifier.</p>
        <dl class="pr-meta-dl">
          <div class="pr-meta-row">
            <dt>Daily Budget</dt>
            <dd>{{ formatCount(access?.daily_token_budget ?? 500000) }} tokens</dd>
          </div>
          <div class="pr-meta-row">
            <dt>Rate Limit</dt>
            <dd>{{ access?.rate_limit_per_min ?? 10 }} / min &middot; {{ access?.rate_limit_per_day ?? 100 }} / day</dd>
          </div>
        </dl>
        <div class="pr-actions">
          <router-link to="/access" class="pt-btn pt-btn-primary">Adjust Limits</router-link>
        </div>
      </section>
    </div>
  </div>
</template>

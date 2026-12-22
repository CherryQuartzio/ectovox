<script setup lang="ts">
import { onMounted, ref } from 'vue';
import {
  apiJson,
  type AccessSettings,
  type EmbeddingSettings,
  type IndexStatsResponse,
  type ModelRecord,
  type SourceRecord,
} from '@/lib/api';

interface LiveIndexStats extends IndexStatsResponse {
  running?: boolean;
  tokens_today?: number;
}

const sources = ref<SourceRecord[]>([]);
const models = ref<ModelRecord[]>([]);
const embedding = ref<EmbeddingSettings | null>(null);
const access = ref<AccessSettings | null>(null);
const stats = ref<LiveIndexStats | null>(null);
const statusMsg = ref('');
const statusKind = ref<'info' | 'error'>('info');

function formatCount(n: number): string {
  return n.toLocaleString();
}

function formatBytes(bytes: number): string {
  if (bytes <= 0) return '0 KB';
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatRelative(iso: string | null | undefined): string {
  if (!iso) return '—';
  const diffSec = Math.max(0, Math.round((Date.now() - Date.parse(iso)) / 1000));
  if (diffSec < 60) return `${diffSec}s ago`;
  if (diffSec < 3600) return `${Math.round(diffSec / 60)}m ago`;
  if (diffSec < 86400) return `${Math.round(diffSec / 3600)}h ago`;
  return `${Math.round(diffSec / 86400)}d ago`;
}

async function load(): Promise<void> {
  try {
    const [srcRes, modRes, embRes, accRes, statRes] = await Promise.all([
      apiJson<SourceRecord[]>('/admin/api/sources'),
      apiJson<ModelRecord[]>('/admin/api/models'),
      apiJson<EmbeddingSettings>('/admin/api/settings/embedding'),
      apiJson<AccessSettings>('/admin/api/settings/access'),
      apiJson<LiveIndexStats>('/admin/api/index/stats'),
    ]);
    sources.value = srcRes;
    models.value = modRes;
    embedding.value = embRes;
    access.value = accRes;
    stats.value = statRes;
  } catch (err) {
    statusKind.value = 'error';
    statusMsg.value = err instanceof Error ? err.message : 'Failed to load overview metrics.';
  }
}

const enabledSources = () => sources.value.filter((s) => s.enabled).length;
const enabledModels = () => models.value.filter((m) => m.enabled);
const defaultModel = () => enabledModels().find((m) => m.is_default) || enabledModels()[0];
const budgetPct = () => {
  const limit = access.value?.daily_token_budget ?? 0;
  const used = stats.value?.tokens_today ?? 0;
  if (limit <= 0) return 'Unlimited';
  return `${Math.min(100, Math.round((used / limit) * 100))}% today`;
};

async function triggerRebuild(): Promise<void> {
  try {
    await apiJson<void>('/admin/api/index/rebuild', { method: 'POST' });
    statusKind.value = 'info';
    statusMsg.value = 'Queued background index rebuild across all enabled sources.';
    await load();
  } catch (err) {
    statusKind.value = 'error';
    statusMsg.value = err instanceof Error ? err.message : 'Failed to start index rebuild.';
  }
}

onMounted(() => {
  void load();
});
</script>

<template>
  <div style="display: flex; flex-direction: column; gap: 1.25rem;">
    <div role="status" aria-live="polite" :class="statusMsg ? ['pt-banner', statusKind === 'error' ? 'is-error' : ''] : 'sr-only'">
      {{ statusMsg }}
    </div>

    <div v-if="stats?.last_rebuild_error" class="pt-banner is-error">
      <strong>Last rebuild error:</strong> {{ stats.last_rebuild_error }}
    </div>
    <div v-if="stats?.last_classifier_error" class="pt-banner is-warning">
      <strong>Guardrail classifier warning:</strong> {{ stats.last_classifier_error }}
    </div>

    <section class="pt-card" style="gap: 1rem; padding: 1.15rem 1.25rem;" aria-labelledby="stats-heading">
      <div style="display: flex; align-items: flex-start; justify-content: space-between; gap: 1rem; flex-wrap: wrap;">
        <div>
          <div style="display: flex; align-items: center; gap: 0.6rem; flex-wrap: wrap;">
            <h2 id="stats-heading" class="pr-card-title">Indexing Statistics</h2>
            <span class="pr-badge" :class="stats?.running ? 'is-warn' : stats?.ready ? 'is-ok' : ''">
              {{ stats?.running ? 'Rebuilding…' : stats?.ready ? 'Ready' : 'Not indexed' }}
            </span>
          </div>
          <p style="margin: 0.2rem 0 0; font-size: 0.82rem; color: var(--ev-contrast-2);">
            <code>/data/ectovox.db</code> &middot; {{ formatBytes(stats?.db_size_bytes ?? 0) }} &middot; Hybrid <code>sqlite-vec</code> + <code>FTS5</code>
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
          <span class="ev-stat-value">{{ formatCount(stats?.documents ?? 0) }}</span>
          <span class="ev-stat-sub">{{ enabledSources() }} active sources</span>
        </div>
        <div class="ev-stat-tile">
          <span class="ev-stat-label">Total Chunks</span>
          <span class="ev-stat-value">{{ formatCount(stats?.chunks ?? 0) }}</span>
          <span class="ev-stat-sub">Hybrid vector + FTS5</span>
        </div>
        <div class="ev-stat-tile">
          <span class="ev-stat-label">Excluded by Tags</span>
          <span class="ev-stat-value">{{ formatCount(stats?.excluded ?? 0) }}</span>
          <span class="ev-stat-sub">Per-source rules</span>
        </div>
        <div class="ev-stat-tile">
          <span class="ev-stat-label">Last Sync</span>
          <span class="ev-stat-value">{{ formatRelative(stats?.last_sync_at) }}</span>
          <span class="ev-stat-sub">{{ stats?.running ? 'Sync in progress' : 'Auto-refresh enabled' }}</span>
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
          <span class="pr-badge">{{ budgetPct() }}</span>
        </div>
        <p class="pr-card-desc">Daily token budget, rate limits, and topic classifier.</p>
        <dl class="pr-meta-dl">
          <div class="pr-meta-row">
            <dt>Daily Budget</dt>
            <dd>{{ formatCount(stats?.tokens_today ?? 0) }} / {{ formatCount(access?.daily_token_budget ?? 500000) }} tokens</dd>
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

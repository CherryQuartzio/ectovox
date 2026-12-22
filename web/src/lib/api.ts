export class ApiError extends Error {
  constructor(
    message: string,
    public readonly status: number,
  ) {
    super(message);
    this.name = 'ApiError';
  }

  get unauthorized(): boolean {
    return this.status === 401;
  }
}

let unauthorizedHandler: (() => void) | null = null;

export function setUnauthorizedHandler(fn: (() => void) | null): void {
  unauthorizedHandler = fn;
}

export async function apiJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  if (init.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  const resp = await fetch(path, {
    credentials: 'same-origin',
    ...init,
    headers,
  });

  if (resp.status === 204) {
    return undefined as T;
  }

  if (!resp.ok) {
    let message = `Request failed (${resp.status})`;
    try {
      const err = (await resp.json()) as { error?: string };
      if (err?.error) message = err.error;
    } catch {
      // ignore non-JSON errors
    }
    if (resp.status === 401 && path !== '/admin/api/login' && path !== '/admin/api/me') {
      unauthorizedHandler?.();
    }
    throw new ApiError(message, resp.status);
  }

  return (await resp.json()) as T;
}

export type TagFilterMode = 'exclude' | 'include';
export type SourceKind = 'ghost' | 'quartz';
export type LlmProvider = 'openai' | 'anthropic';

export interface SourceRecord {
  id: string;
  name: string;
  kind: SourceKind;
  enabled: boolean;
  location: string;
  public_base_url: string;
  fetch_mode: string;
  has_api_key: boolean;
  tag_mode: TagFilterMode;
  tags: string[];
  skip_index_pages: boolean;
  ignore_encrypted: boolean;
  last_sync_at: string | null;
  last_indexed_count: number;
  last_excluded_count: number;
  last_error: string | null;
}

export interface ModelRecord {
  id: string;
  display_name: string;
  model_id: string;
  provider: LlmProvider;
  base_url: string;
  has_api_key: boolean;
  context_limit: number;
  reasoning_effort: string;
  supports_reasoning_effort: boolean;
  enabled: boolean;
  is_default: boolean;
  sort_order: number;
}

export interface AssistantSettings {
  site_name: string;
  author_name: string;
  system_prompt: string;
  refusal_message: string;
  guardrails_enabled: boolean;
  guardrail_model_id: string;
  enable_reasoning: boolean;
}

export interface IndexSettings {
  chunk_size: number;
  chunk_overlap: number;
  top_k: number;
  hybrid_search: boolean;
  refresh_minutes: number;
}

export interface EmbeddingSettings {
  backend: 'preset' | 'hf_onnx' | 'remote';
  model_id: string;
  onnx_file: string;
  pooling: 'mean' | 'cls' | 'last';
  remote_base_url: string;
  truncate_dim: number;
  query_prompt: string;
  document_prompt: string;
  cpu_threads: number;
  has_hf_token?: boolean;
  has_api_key?: boolean;
}

export interface AccessSettings {
  rate_limit_per_min: number;
  rate_limit_per_day: number;
  daily_token_budget: number;
  max_messages: number;
  max_message_chars: number;
  allowed_origins: string[];
  session_ttl_days: number;
  allow_private_urls: boolean;
  trusted_proxies: string[];
  has_webhook_secret?: boolean;
}

export interface PublicModelsResponse {
  default: string | null;
  models: string[];
  model_details: Array<{ id: string; display_name: string; context_limit: number }>;
}

export interface IndexStatsResponse {
  ready: boolean;
  running?: boolean;
  documents: number;
  chunks: number;
  excluded: number;
  db_size_bytes: number;
  last_sync_at: string | null;
  tokens_today?: number;
  last_rebuild_error?: string | null;
  last_classifier_error?: string | null;
}

export interface IndexedDocumentRow {
  id: string;
  source_id: string;
  title: string;
  url: string;
  tags: string[];
  status: string;
  chunk_count: number;
  updated_at: string;
}

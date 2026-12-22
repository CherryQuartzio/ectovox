<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { apiJson, type AccessSettings } from '@/lib/api';
import EvSwitch from '@/components/EvSwitch.vue';

const form = ref<AccessSettings>({
  rate_limit_per_min: 10,
  rate_limit_per_day: 100,
  daily_token_budget: 500000,
  max_messages: 20,
  max_message_chars: 4000,
  allowed_origins: [],
  session_ttl_days: 7,
  allow_private_urls: false,
  trusted_proxies: [],
});
const loaded = ref(false);
const originsText = ref('');
const proxiesText = ref('');
const rotatedSecret = ref('');
const currentPassword = ref('');
const newPassword = ref('');
const status = ref('');
const statusKind = ref<'info' | 'error'>('info');

function notify(msg: string, kind: 'info' | 'error' = 'info'): void {
  status.value = msg;
  statusKind.value = kind;
}

async function load(): Promise<void> {
  try {
    const res = await apiJson<AccessSettings>('/admin/api/settings/access');
    form.value = res;
    originsText.value = (res.allowed_origins || []).join('\n');
    proxiesText.value = (res.trusted_proxies || []).join('\n');
    loaded.value = true;
  } catch (err) {
    loaded.value = false;
    notify(err instanceof Error ? err.message : 'Failed to load access settings.', 'error');
  }
}

async function saveAccess(): Promise<void> {
  if (!loaded.value) return;
  const payload = {
    ...form.value,
    allowed_origins: originsText.value
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean),
    trusted_proxies: proxiesText.value
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean),
  };
  try {
    form.value = await apiJson<AccessSettings>('/admin/api/settings/access', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
    notify('Saved abuse controls & CORS settings.');
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to save settings.', 'error');
  }
}

async function rotateWebhook(): Promise<void> {
  try {
    const res = await apiJson<{ secret: string }>('/admin/api/access/webhook/rotate', {
      method: 'POST',
    });
    rotatedSecret.value = res.secret;
    form.value.has_webhook_secret = true;
    notify('Rotated webhook secret. Copy the new value below — it is shown only once.');
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to rotate secret.', 'error');
  }
}

async function changePassword(): Promise<void> {
  try {
    await apiJson<void>('/admin/api/password', {
      method: 'POST',
      body: JSON.stringify({
        current_password: currentPassword.value,
        new_password: newPassword.value,
      }),
    });
    currentPassword.value = '';
    newPassword.value = '';
    notify('Password updated. Reload to sign in again with your new password.');
  } catch (err) {
    notify(err instanceof Error ? err.message : 'Failed to update password.', 'error');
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
        <h2 class="pr-card-title">Abuse Controls &amp; CORS</h2>
        <div class="grid grid-cols-2 gap-3">
          <div>
            <label class="pt-field-label" for="ac-min">Rate limit / min</label>
            <input id="ac-min" v-model.number="form.rate_limit_per_min" type="number" min="1" class="pt-input font-mono-code" />
          </div>
          <div>
            <label class="pt-field-label" for="ac-day">Rate limit / day</label>
            <input id="ac-day" v-model.number="form.rate_limit_per_day" type="number" min="0" class="pt-input font-mono-code" />
          </div>
          <div>
            <label class="pt-field-label" for="ac-tok">Daily token budget</label>
            <input id="ac-tok" v-model.number="form.daily_token_budget" type="number" min="0" class="pt-input font-mono-code" />
          </div>
          <div>
            <label class="pt-field-label" for="ac-msg">Max messages / chat</label>
            <input id="ac-msg" v-model.number="form.max_messages" type="number" min="1" class="pt-input font-mono-code" />
          </div>
          <div class="col-span-2">
            <label class="pt-field-label" for="ac-chars">Max characters / message</label>
            <input id="ac-chars" v-model.number="form.max_message_chars" type="number" min="100" class="pt-input font-mono-code" />
          </div>
        </div>
        <div>
          <label class="pt-field-label" for="ac-cors">Allowed CORS origins (one per line)</label>
          <textarea id="ac-cors" v-model="originsText" class="pt-textarea font-mono-code" style="font-size: 0.82rem; min-height: 76px;" placeholder="https://example.com" />
        </div>
        <div>
          <label class="pt-field-label" for="ac-proxies">Trusted reverse proxy IPs (one per line)</label>
          <textarea id="ac-proxies" v-model="proxiesText" class="pt-textarea font-mono-code" style="font-size: 0.82rem; min-height: 60px;" placeholder="172.17.0.1" />
        </div>
        <div style="display: flex; align-items: center; justify-content: space-between; gap: 1rem;">
          <div>
            <div style="font-size: 0.88rem; font-weight: 600; color: var(--ev-contrast);">Allow private/local outbound URLs</div>
            <div style="font-size: 0.78rem; color: var(--ev-contrast-2);">Enable for LAN Ollama, vLLM, or internal Ghost services.</div>
          </div>
          <EvSwitch v-model="form.allow_private_urls" label="Allow private/local outbound URLs" />
        </div>
        <div>
          <label class="pt-field-label" for="ac-webhook">Webhook refresh secret (<code>POST /admin/refresh</code>)</label>
          <div style="display: flex; gap: 0.5rem; align-items: center;">
            <input
              id="ac-webhook"
              :value="rotatedSecret || (form.has_webhook_secret ? 'Saved (encrypted)' : 'Not generated yet')"
              readonly
              class="pt-input font-mono-code"
            />
            <button type="button" class="pt-btn" style="flex-shrink: 0; min-height: 38px;" @click="rotateWebhook">Rotate</button>
          </div>
        </div>
        <div class="pr-actions" style="justify-content: flex-end;">
          <button type="button" class="pt-btn pt-btn-primary" :disabled="!loaded" @click="saveAccess">Save Controls</button>
        </div>
      </article>

      <article class="pt-card pr-card">
        <h2 class="pr-card-title">Admin Authentication</h2>
        <p class="pr-card-desc">Argon2id hash stored in <code>ectovox.db</code> with <code>HttpOnly</code>, <code>SameSite=Lax</code> session cookies.</p>
        <div>
          <label class="pt-field-label" for="pw-cur">Current password</label>
          <input id="pw-cur" v-model="currentPassword" type="password" autocomplete="current-password" class="pt-input" />
        </div>
        <div>
          <label class="pt-field-label" for="pw-new">New password</label>
          <input id="pw-new" v-model="newPassword" type="password" autocomplete="new-password" class="pt-input" />
        </div>
        <div>
          <label class="pt-field-label" for="pw-ttl">Session lifetime (days)</label>
          <input id="pw-ttl" v-model.number="form.session_ttl_days" type="number" min="1" max="365" class="pt-input font-mono-code" />
        </div>
        <div class="pr-actions" style="justify-content: flex-end;">
          <button type="button" class="pt-btn pt-btn-primary" :disabled="!loaded" @click="changePassword">Update Password</button>
        </div>
      </article>
    </div>
  </div>
</template>

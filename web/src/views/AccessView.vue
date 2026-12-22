<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { apiJson, type AccessSettings } from '@/lib/api';

const form = ref<AccessSettings>({
  rate_limit_per_min: 10,
  rate_limit_per_day: 100,
  daily_token_budget: 500000,
  max_messages: 20,
  max_message_chars: 4000,
  allowed_origins: [],
  session_ttl_days: 7,
});
const originsText = ref('');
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
  const res = await apiJson<AccessSettings>('/admin/api/settings/access');
  form.value = res;
  originsText.value = (res.allowed_origins || []).join('\n');
}

async function saveAccess(): Promise<void> {
  const payload = {
    ...form.value,
    allowed_origins: originsText.value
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
    <div v-if="status" class="pt-banner" :class="{ 'is-error': statusKind === 'error' }" aria-live="polite">
      {{ status }}
    </div>

    <div class="pr-grid">
      <article class="pt-card pr-card">
        <h2 class="pr-card-title">Abuse Controls &amp; CORS</h2>
        <div class="grid grid-cols-2 gap-3">
          <div>
            <label class="pt-field-label" for="ac-min">Rate limit / min</label>
            <input id="ac-min" v-model.number="form.rate_limit_per_min" type="number" class="pt-input font-mono-code" />
          </div>
          <div>
            <label class="pt-field-label" for="ac-day">Rate limit / day</label>
            <input id="ac-day" v-model.number="form.rate_limit_per_day" type="number" class="pt-input font-mono-code" />
          </div>
          <div>
            <label class="pt-field-label" for="ac-tok">Daily token budget</label>
            <input id="ac-tok" v-model.number="form.daily_token_budget" type="number" class="pt-input font-mono-code" />
          </div>
          <div>
            <label class="pt-field-label" for="ac-msg">Max messages / chat</label>
            <input id="ac-msg" v-model.number="form.max_messages" type="number" class="pt-input font-mono-code" />
          </div>
        </div>
        <div>
          <label class="pt-field-label" for="ac-cors">Allowed CORS origins (one per line)</label>
          <textarea id="ac-cors" v-model="originsText" class="pt-textarea font-mono-code" style="font-size: 0.82rem; min-height: 76px;" placeholder="https://example.com" />
        </div>
        <div>
          <span class="pt-field-label">Webhook refresh secret (<code>POST /admin/refresh</code>)</span>
          <div style="display: flex; gap: 0.5rem; align-items: center;">
            <input
              :value="rotatedSecret || (form.has_webhook_secret ? 'Saved (encrypted)' : 'Not generated yet')"
              readonly
              class="pt-input font-mono-code"
            />
            <button type="button" class="pt-btn" style="flex-shrink: 0; min-height: 38px;" @click="rotateWebhook">Rotate</button>
          </div>
        </div>
        <div class="pr-actions" style="justify-content: flex-end;">
          <button type="button" class="pt-btn pt-btn-primary" @click="saveAccess">Save Controls</button>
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
          <input id="pw-ttl" v-model.number="form.session_ttl_days" type="number" class="pt-input font-mono-code" />
        </div>
        <div class="pr-actions" style="justify-content: flex-end;">
          <button type="button" class="pt-btn pt-btn-primary" @click="changePassword">Update Password</button>
        </div>
      </article>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import { ApiError, apiJson } from '@/lib/api';

const emit = defineEmits<{
  signedIn: [];
}>();

const password = ref('');
const showPassword = ref(false);
const error = ref('');
const submitting = ref(false);

async function submit(): Promise<void> {
  if (!password.value) {
    error.value = 'Please enter your admin password.';
    return;
  }
  error.value = '';
  submitting.value = true;
  try {
    await apiJson('/admin/api/login', {
      method: 'POST',
      body: JSON.stringify({ password: password.value }),
    });
    emit('signedIn');
  } catch (err) {
    if (err instanceof ApiError && err.unauthorized) {
      error.value = 'Invalid password.';
    } else {
      error.value = err instanceof Error ? err.message : 'Unable to sign in.';
    }
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <main style="min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 1.5rem;">
    <div class="pt-card" style="width: 100%; max-width: 400px; padding: 1.5rem; gap: 1rem;">
      <div>
        <h1 style="margin: 0 0 0.3rem; font-size: 1.35rem; font-weight: 700; color: var(--ev-contrast);">
          Ectovox Settings
        </h1>
        <p class="pr-card-desc">
          Sign in with your admin password to manage sources, models, and indexing.
        </p>
      </div>

      <div v-if="error" class="pt-banner is-error" role="alert">
        {{ error }}
      </div>

      <form style="display: flex; flex-direction: column; gap: 0.9rem;" @submit.prevent="submit">
        <div>
          <label for="admin-password" class="pt-field-label">Admin password</label>
          <div style="display: flex; gap: 0.5rem;">
            <input
              id="admin-password"
              v-model="password"
              :type="showPassword ? 'text' : 'password'"
              autocomplete="current-password"
              class="pt-input"
              placeholder="Enter admin password"
            />
            <button
              type="button"
              class="pt-btn"
              style="flex-shrink: 0; min-height: 38px; padding: 0 0.8rem;"
              :aria-label="showPassword ? 'Hide password' : 'Show password'"
              @click="showPassword = !showPassword"
            >
              <i :class="showPassword ? 'fa-regular fa-eye-slash' : 'fa-regular fa-eye'" aria-hidden="true" />
            </button>
          </div>
          <p style="margin: 0.45rem 0 0; font-size: 0.78rem; color: var(--ev-contrast-2); line-height: 1.45;">
            Bootstrapped from <code>ECTOVOX_ADMIN_PASSWORD</code> on first run.
          </p>
        </div>

        <button type="submit" class="pt-btn pt-btn-primary" style="width: 100%;" :disabled="submitting">
          {{ submitting ? 'Signing in…' : 'Sign in' }}
        </button>
      </form>
    </div>
  </main>
</template>

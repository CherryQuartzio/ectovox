<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue';
import { apiJson, setUnauthorizedHandler } from '@/lib/api';
import AdminLayout from '@/layouts/AdminLayout.vue';
import LoginView from '@/views/LoginView.vue';

const checking = ref(true);
const authenticated = ref(false);

async function checkSession(): Promise<void> {
  checking.value = true;
  try {
    const res = await apiJson<{ authenticated: boolean }>('/admin/api/me');
    authenticated.value = Boolean(res.authenticated);
  } catch {
    authenticated.value = false;
  } finally {
    checking.value = false;
  }
}

async function signOut(): Promise<void> {
  try {
    await apiJson<void>('/admin/api/logout', { method: 'POST' });
  } catch {
    // ignore logout errors
  }
  authenticated.value = false;
}

onMounted(() => {
  setUnauthorizedHandler(() => {
    authenticated.value = false;
  });
  void checkSession();
});

onUnmounted(() => {
  setUnauthorizedHandler(null);
});
</script>

<template>
  <div v-if="checking" style="min-height: 100vh; display: flex; align-items: center; justify-content: center; color: var(--ev-contrast-2);">
    Loading…
  </div>
  <LoginView v-else-if="!authenticated" @signed-in="authenticated = true" />
  <AdminLayout v-else @sign-out="signOut" />
</template>

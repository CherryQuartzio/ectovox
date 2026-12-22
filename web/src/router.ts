import { createRouter, createWebHistory } from 'vue-router';
import OverviewView from './views/OverviewView.vue';
import AssistantView from './views/AssistantView.vue';
import SourcesView from './views/SourcesView.vue';
import EmbeddingsView from './views/EmbeddingsView.vue';
import IndexView from './views/IndexView.vue';
import ModelsView from './views/ModelsView.vue';
import AccessView from './views/AccessView.vue';

export const router = createRouter({
  history: createWebHistory('/admin/'),
  routes: [
    { path: '/', name: 'overview', component: OverviewView },
    { path: '/assistant', name: 'assistant', component: AssistantView },
    { path: '/sources', name: 'sources', component: SourcesView },
    { path: '/embeddings', name: 'embeddings', component: EmbeddingsView },
    { path: '/index', name: 'index', component: IndexView },
    { path: '/models', name: 'models', component: ModelsView },
    { path: '/access', name: 'access', component: AccessView },
  ],
});

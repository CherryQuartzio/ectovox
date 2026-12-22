<script setup lang="ts">
const props = defineProps<{
  modelValue: boolean;
  label: string;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: boolean];
}>();
</script>

<template>
  <button
    type="button"
    class="ev-switch"
    role="switch"
    :aria-checked="props.modelValue ? 'true' : 'false'"
    :aria-label="props.label"
    @click="emit('update:modelValue', !props.modelValue)"
  />
</template>

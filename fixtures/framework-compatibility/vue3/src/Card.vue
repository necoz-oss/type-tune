<script setup lang="ts">
import type { Person } from '@/feature/model';
const person: Person = { name: 'Ada' };
</script>
<template><p>{{ person.name }}</p></template>
<style scoped>p { color: red; }</style>

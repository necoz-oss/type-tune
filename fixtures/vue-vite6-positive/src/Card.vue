<script setup lang="ts">
import type { Person } from './model';

const person: Person = { name: 'Ada' };
</script>

<template><p>🧭 {{ person.name }}</p></template>

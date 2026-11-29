<script lang="ts">
import Vue from 'vue';
import type { Person } from '../model';
const person: Person = { name: 'Ada' };
export default Vue.extend({ data: () => ({ person }) });
</script>
<template><p>{{ person.name }}</p></template>

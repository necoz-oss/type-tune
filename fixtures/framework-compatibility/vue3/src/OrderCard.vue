<script lang="ts">
import { defineComponent } from 'vue';
import type { Order } from '@/beta/index';
const order: Order = { id: 'one' };
export default defineComponent({ data: () => ({ order }) });
</script>
<template><p>{{ order.id }}</p></template>

<template>
  <!--
    How to reach the space, from `[branding]` (#304). Used by the neutral
    fallbacks; renders nothing at all when the space has configured nothing, so a
    fallback never shows an empty "Contact" heading.
  -->
  <section v-if="email || links.length" class="space-y-3">
    <h2 class="text-xl font-semibold">Get in touch</h2>
    <p v-if="email">
      Write to
      <a :href="`mailto:${email}`" class="link link-primary">{{ email }}</a
      >.
    </p>
    <ul v-if="links.length" class="flex flex-wrap gap-3">
      <li v-for="l in links" :key="l.url">
        <a :href="l.url" target="_blank" rel="noopener" class="btn btn-sm btn-outline">{{
          l.label
        }}</a>
      </li>
    </ul>
  </section>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { useConfigStore } from '@/stores/config'

const configStore = useConfigStore()
const email = computed(() => configStore.contactEmail())
const links = computed(() => configStore.brandLinks())
</script>

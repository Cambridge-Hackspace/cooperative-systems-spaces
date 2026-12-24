<template>
  <!-- The space's own nonprofit page, from the site-pages repository (#304). -->
  <div class="container mx-auto px-4 py-8">
    <BrandPage slug="nonprofit">
      <template #fallback>
        <h1 class="text-4xl font-bold mb-4">Non-profit status</h1>
        <p class="text-base-content/80 mb-6">
          {{ siteName }} hasn't published details of its non-profit status.
        </p>
        <BrandContact />
      </template>
    </BrandPage>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import BrandContact from '@/components/BrandContact.vue'
import BrandPage from '@/components/BrandPage.vue'
import { useConfigStore } from '@/stores/config'

const configStore = useConfigStore()
const siteName = computed(() => configStore.siteName())
</script>

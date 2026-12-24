<template>
  <!-- The space's own terms page, from the site-pages repository (#304). -->
  <div class="container mx-auto px-4 py-8">
    <BrandPage slug="terms">
      <template #fallback>
        <h1 class="text-4xl font-bold mb-4">Terms and conditions</h1>
        <p class="text-base-content/80 mb-6">
          {{ siteName }} hasn't published its terms and conditions yet.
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

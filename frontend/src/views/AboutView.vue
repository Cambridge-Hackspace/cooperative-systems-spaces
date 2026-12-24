<template>
  <!-- The space's own about page, from the site-pages repository (#304). -->
  <div class="container mx-auto px-4 py-8">
    <BrandPage slug="about">
      <template #fallback>
        <h1 class="text-4xl font-bold mb-4">About {{ siteName }}</h1>
        <p class="text-base-content/80 mb-6">{{ siteName }} hasn't written its about page yet.</p>
        <BrandContact />
      </template>
    </BrandPage>
    <p
      class="mx-auto max-w-3xl mt-10 pt-6 border-t border-base-content/20 text-sm text-base-content/60"
    >
      Interested in the open-source software running this site?
      <router-link to="/platform" class="link link-primary">Read about the platform</router-link>.
    </p>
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

<template>
  <PagesRefreshCard
    data-test="wiki-card"
    title="Wiki Pages"
    blurb="Refresh wiki pages from the Git repository."
    button="Refresh Wiki"
    icon="M12 6.253v13m0-13C10.832 5.477 9.246 5 7.5 5S4.168 5.477 3 6.253v13C4.168 18.477 5.754 18 7.5 18s3.332.477 4.5 1.253m0-13C13.168 5.477 14.754 5 16.5 5c1.747 0 3.332.477 4.5 1.253v13C19.832 18.477 18.247 18 16.5 18c-1.746 0-3.332.477-4.5 1.253"
    :refresh="pagesAdminApi.refreshWiki"
    done="Wiki pages refreshed successfully"
    failed="Failed to refresh wiki pages"
  />
</template>

<script setup lang="ts">
import PagesRefreshCard from '@/components/PagesRefreshCard.vue'
import { pagesAdminApi } from '@/utils/api'
</script>

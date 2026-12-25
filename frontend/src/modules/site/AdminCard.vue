<template>
  <PagesRefreshCard
    data-test="site-card"
    title="Site Pages"
    blurb="Refresh site pages from the Git repository."
    button="Refresh Site"
    icon="M7 21h10a2 2 0 002-2V9.414a1 1 0 00-.293-.707l-5.414-5.414A1 1 0 0012.586 3H7a2 2 0 00-2 2v14a2 2 0 002 2z"
    :refresh="pagesAdminApi.refreshSite"
    done="Site pages refreshed successfully"
    failed="Failed to refresh site pages"
  />
</template>

<script setup lang="ts">
import PagesRefreshCard from '@/components/PagesRefreshCard.vue'
import { pagesAdminApi } from '@/utils/api'
</script>

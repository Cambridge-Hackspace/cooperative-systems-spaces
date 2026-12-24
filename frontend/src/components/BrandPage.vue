<template>
  <!--
    One of the space's own pages (#304): About, Contact, Directions, Terms...
    The wording lives in the site-pages repository, not in this code. When the
    space has written the page it is shown; when it has not (a 404), the
    `fallback` slot is -- a neutral page built from the branding settings, so a
    fresh deployment shows something true rather than another space's text.
    Any other failure is an error, not a fallback: a server that is down must
    not quietly turn a space's terms into "not published yet".
  -->
  <div>
    <div v-if="state === 'loading'" class="flex justify-center py-16" aria-live="polite">
      <span class="loading loading-spinner loading-lg" aria-label="Loading"></span>
    </div>
    <div v-else-if="state === 'error'" class="alert alert-error max-w-3xl mx-auto" role="alert">
      <span>{{ errorText }}</span>
    </div>
    <article v-else-if="state === 'page' && page" class="brand-page mx-auto max-w-3xl">
      <!-- Deliberate and narrow, as in PageViewer: the server renders the
           markdown with comrak's default options, which escape raw HTML. -->
      <!-- eslint-disable-next-line vue/no-v-html -->
      <div class="markdown-content text-base-content" v-html="page.html_content"></div>
    </article>
    <div v-else class="mx-auto max-w-3xl">
      <slot name="fallback" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'

interface SitePage {
  title: string
  html_content: string
  slug: string
}

const props = defineProps<{
  /** The page's slug in the site repository (`about` for ABOUT.md), or
   *  `index` for the repository's configured index page. */
  slug: string
}>()

const state = ref<'loading' | 'page' | 'missing' | 'error'>('loading')
const page = ref<SitePage | null>(null)
const errorText = ref('')

async function load(slug: string) {
  state.value = 'loading'
  page.value = null
  try {
    const response = await fetch(`/api/pages/page/${encodeURIComponent(slug)}`)
    if (response.status === 404) {
      state.value = 'missing'
      return
    }
    if (!response.ok) {
      errorText.value = `This page couldn't be loaded (${response.status}). Try again shortly.`
      state.value = 'error'
      return
    }
    page.value = (await response.json()) as SitePage
    state.value = 'page'
  } catch {
    errorText.value = "This page couldn't be loaded. Check your connection and try again."
    state.value = 'error'
  }
}

watch(
  () => props.slug,
  (slug) => void load(slug),
  { immediate: true }
)
</script>

<style scoped>
/* Markdown arrives as plain HTML; Preflight flattens headings, so size them. */
.brand-page :deep(h1) {
  font-size: 2.5rem;
  font-weight: 700;
  margin: 0 0 1rem;
}
.brand-page :deep(h2) {
  font-size: 1.5rem;
  font-weight: 600;
  margin: 2rem 0 0.5rem;
}
.brand-page :deep(h3) {
  font-size: 1.25rem;
  font-weight: 700;
  margin: 1.5rem 0 0.5rem;
}
.brand-page :deep(p),
.brand-page :deep(ul),
.brand-page :deep(ol) {
  margin: 0 0 1rem;
  line-height: 1.65;
}
.brand-page :deep(ul) {
  list-style: disc;
  padding-left: 1.5rem;
}
.brand-page :deep(ol) {
  list-style: decimal;
  padding-left: 1.5rem;
}
.brand-page :deep(a) {
  text-decoration: underline;
}
.brand-page :deep(img) {
  max-width: 100%;
  height: auto;
}
.brand-page :deep(hr) {
  margin: 2rem 0;
  border-color: currentColor;
  opacity: 0.25;
}
</style>

<template>
  <div class="card bg-base-100 shadow-xl" data-test="visitors-card">
    <!-- What guests read and agree to at the visitor kiosk (#256). -->
    <div class="card-body">
      <h2 class="card-title">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M9 12h6m-6 4h6m2 5H7a2 2 0 01-2-2V5a2 2 0 012-2h5.586a1 1 0 01.707.293l5.414 5.414a1 1 0 01.293.707V19a2 2 0 01-2 2z"
          />
        </svg>
        Visitors
      </h2>
      <p>What guests read and agree to at the visitor kiosk.</p>
      <div class="card-actions justify-end">
        <router-link to="/admin/visitors" class="btn btn-primary btn-sm"
          >Visitor documents</router-link
        >
      </div>
    </div>
  </div>
</template>

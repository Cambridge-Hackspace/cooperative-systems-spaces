<template>
  <div class="card bg-base-100 shadow-xl" data-test="tool-billing-card">
    <div class="card-body">
      <h2 class="card-title">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M11 5H6a2 2 0 00-2 2v11a2 2 0 002 2h11a2 2 0 002-2v-5m-1.414-9.414a2 2 0 112.828 2.828L11.828 15H9v-2.828l8.586-8.586z"
          />
        </svg>
        Tool Billing
      </h2>
      <p>Metered tool-billing status and a member's tool-use sessions.</p>
      <div class="card-actions justify-end">
        <router-link to="/admin/tool-billing" class="btn btn-primary btn-sm">
          Manage Tool Billing
        </router-link>
      </div>
    </div>
  </div>
</template>

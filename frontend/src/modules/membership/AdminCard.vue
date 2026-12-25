<template>
  <div class="card bg-base-100 shadow-xl" data-test="membership-card">
    <div class="card-body">
      <h2 class="card-title">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M3 10h18M7 15h1m4 0h1m-7 4h12a3 3 0 003-3V8a3 3 0 00-3-3H6a3 3 0 00-3 3v8a3 3 0 003 3z"
          />
        </svg>
        Membership
      </h2>
      <p>Dues status, recent renewal runs, a manual reconcile, and logging cash payments.</p>
      <div class="card-actions justify-end">
        <router-link to="/admin/membership" class="btn btn-primary btn-sm">
          Manage Membership
        </router-link>
      </div>
    </div>
  </div>
</template>

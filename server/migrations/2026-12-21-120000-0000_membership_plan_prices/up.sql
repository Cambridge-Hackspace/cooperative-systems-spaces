-- Stripe prices map to membership plans (#273).
--
-- A price belongs to at most one plan; a plan may have several (a space that
-- re-created its price has two for the same dues). One of a plan's prices is
-- the one a new checkout sells.
--
-- The default plan's checkout price is not here. It is `stripe.price_id` in
-- the server configuration, as the default plan's dues are `[membership]`'s:
-- an existing deployment sells what it sold before, with no row to drift.
CREATE TABLE membership_plan_prices (
    price_id TEXT PRIMARY KEY CHECK (btrim(price_id) <> ''),
    plan_id UUID NOT NULL REFERENCES membership_plans (id) ON DELETE CASCADE,
    is_checkout BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX membership_plan_prices_one_checkout_idx
    ON membership_plan_prices (plan_id) WHERE is_checkout;
CREATE INDEX membership_plan_prices_plan_idx ON membership_plan_prices (plan_id);

INSERT INTO audit_event_types (name) VALUES ('membership_price_unresolved');

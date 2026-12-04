-- The keeper's local record of the charges it has attempted. The chain stays the
-- source of truth for money moved, these tables let the keeper tell, after a
-- crash, whether an in-flight charge landed.

-- A charge the keeper intends to make: one per subscription and billing period,
-- recorded before the transaction is sent.
CREATE TABLE charge_intent (
    id           BIGSERIAL PRIMARY KEY,
    subscription TEXT        NOT NULL,  -- SubscriptionDelegation address (base-58)
    period_start BIGINT      NOT NULL,  -- unix seconds; derived, not the on-chain current_period_start_ts
    amount       BIGINT      NOT NULL,  -- mint base units
    status       TEXT        NOT NULL DEFAULT 'pending'
                   CHECK (status IN ('pending', 'sent', 'confirmed', 'failed')),
    signature    TEXT,                  -- latest transaction sent
    attempts     INTEGER     NOT NULL DEFAULT 0,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (subscription, period_start)
);

-- The classified result of each submission attempt against an intent.
CREATE TABLE charge_outcome (
    id               BIGSERIAL PRIMARY KEY,
    intent_id        BIGINT      NOT NULL REFERENCES charge_intent (id) ON DELETE CASCADE,
    class            TEXT        NOT NULL
                       CHECK (class IN ('success', 'transient', 'hard', 'terminal')),
    program_error    TEXT,                  -- program error, when the chain returned one
    slot             BIGINT,                -- slot the transaction landed in
    confirmed_amount BIGINT,                -- mint base units, on success
    signature        TEXT,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX charge_outcome_intent_id_idx ON charge_outcome (intent_id);

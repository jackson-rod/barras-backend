-- Who is on Pro and how the server finds out (BAR-53 spec §3.18; BAR-54 plan R4, R5, R8, R11).
-- The plans have no table: they live in code.

-- The person's id at RevenueCat and when they were last read there.
CREATE TABLE barras.billing_customers (
    user_id uuid PRIMARY KEY REFERENCES barras.users (id) ON DELETE CASCADE,
    -- A random UUID version 4, made for RevenueCat alone. Whoever holds it can take the person's
    -- purchases, so it is a credential: no log and no error shows it.
    customer_id uuid NOT NULL UNIQUE,
    created_at timestamptz NOT NULL,
    -- When the last reading kept started; null for somebody never read. A reading that started
    -- earlier writes nothing.
    read_at timestamptz,
    -- When the hourly job reads them again; null when nothing asks for it.
    next_read_at timestamptz,
    CONSTRAINT billing_customers_next_read_after_a_reading_check
        CHECK (next_read_at IS NULL OR read_at IS NOT NULL)
);

-- Serves the pages of the hourly job. Partial, since most people have no subscription.
CREATE INDEX billing_customers_next_read_at_idx
    ON barras.billing_customers (next_read_at, user_id) WHERE next_read_at IS NOT NULL;

-- What the last reading said, as RevenueCat said it; the code decides the plan on each read.
CREATE TABLE barras.subscriptions (
    user_id uuid NOT NULL REFERENCES barras.billing_customers (user_id) ON DELETE CASCADE,
    -- RevenueCat's id. A transfer may leave one subscription under two people for a moment, so it
    -- is unique within a person alone.
    subscription_id text NOT NULL
        CONSTRAINT subscriptions_subscription_id_length_check
            CHECK (char_length(subscription_id) BETWEEN 1 AND 255),
    gives_access boolean NOT NULL,
    -- Null for one paused with no date to go on, or without an end; `gives_access` tells them apart.
    ends_at timestamptz,
    renews boolean NOT NULL,
    -- The three hold the codes of the module's own lists.
    state text NOT NULL,
    store text NOT NULL,
    environment text NOT NULL,
    management_link text
        CONSTRAINT subscriptions_management_link_length_check
            CHECK (char_length(management_link) <= 2048),
    PRIMARY KEY (user_id, subscription_id)
);

-- The notices handled, so that one repeated is known. Never the body, nor whom it named.
CREATE TABLE barras.subscription_events (
    notice_id text PRIMARY KEY
        CONSTRAINT subscription_events_notice_id_length_check
            CHECK (char_length(notice_id) BETWEEN 1 AND 255),
    kind text NOT NULL
        CONSTRAINT subscription_events_kind_length_check
            CHECK (char_length(kind) BETWEEN 1 AND 255),
    handled_at timestamptz NOT NULL
);

-- Serves the job that deletes those older than 90 days.
CREATE INDEX subscription_events_handled_at_idx ON barras.subscription_events (handled_at);

-- The ids still to delete at RevenueCat, of people who deleted their account. It has no reference to
-- a person on purpose, and no time either: the deletion of an account is kept with the time it ended,
-- so a time here would say whose an id was.
CREATE TABLE barras.billing_removals (
    customer_id uuid PRIMARY KEY
);

COMMENT ON TABLE barras.billing_customers IS
    'The random id by which RevenueCat knows each person, and when they were read there.';
COMMENT ON TABLE barras.subscriptions IS
    'The subscriptions of each person, as the last reading of RevenueCat found them.';
COMMENT ON TABLE barras.subscription_events IS
    'The id and the type of each notice of RevenueCat handled, kept 90 days.';
COMMENT ON TABLE barras.billing_removals IS
    'The random ids to delete at RevenueCat, of accounts deleted, with nothing that says whose.';

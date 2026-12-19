-- The investments a person follows, and the dated movements that give each its figures (BAR-22
-- spec §3.20; BAR-24 plan S7). Every time is the one the use case's clock gave, never the
-- database's `now()`.

CREATE TABLE barras.investments (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- Investments mean nothing without their person: whichever way a user is deleted, their
    -- investments go with them, and never block the deletion.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The whole rule of capital's `Name::parse`, the CHECK of `barras.accounts.name`, whose
    -- migration explains each line: a write that skips the domain cannot store a name that every
    -- list of its person's investments would then fail to read.
    name text NOT NULL
        CHECK (
            char_length(name) BETWEEN 1 AND 64
            AND name !~ '[\x01-\x1F\x7F-\x9F]'
            AND name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- The codes of `AssetClass` (ADR-0042), as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives. A code Barras stops offering stays, so that a row that holds
    -- it reads.
    class text NOT NULL CHECK (class IN ('crypto', 'stocks', 'bank')),
    -- The codes of the kernel's `Institution`, those of `accounts.institution`, for the same
    -- reason.
    institution text NOT NULL
        CHECK (
            institution IN (
                'bancolombia', 'davivienda', 'banco_de_bogota', 'bbva', 'scotiabank_colpatria',
                'nu', 'nequi', 'daviplata', 'lulo_bank', 'rappipay', 'binance', 'bitso', 'buda',
                'trii', 'other'
            )
        ),
    -- Only a currency of the list. An investment keeps the one it was created with.
    currency text NOT NULL REFERENCES barras.currencies (code),
    -- The three figures `holding::replay` takes from the movements, written with each of them, so
    -- that a list reads one row per investment and never its movements.
    --
    -- The bounds of `HeldQuantity` and `UnitPrice` (BAR-24 plan S3), on every quantity and price of
    -- these two tables: below 10^18, and at most 28 significant digits. The second counts them as
    -- the number without its point, which is below 10^28 when they are 28 or fewer. `numeric(38,18)`
    -- holds 38, but a `rust_decimal::Decimal` holds 28 for certain, and sqlx's decoder rounds a
    -- longer one without an error: this CHECK is what keeps every stored figure readable as it is.
    quantity numeric(38, 18) NOT NULL
        CHECK (quantity >= 0)
        CONSTRAINT investments_quantity_bounds_check CHECK (
            quantity < 1e18
            AND quantity * power(10::numeric, min_scale(quantity)) < 1e28
        ),
    last_price numeric(38, 18) NULL
        CHECK (last_price >= 0)
        CONSTRAINT investments_last_price_bounds_check CHECK (
            last_price < 1e18
            AND last_price * power(10::numeric, min_scale(last_price)) < 1e28
        ),
    -- Money, at two places (ADR-0008): the rule of `Value::new`. The column holds no number of 10^18
    -- or more anyway; the bound refuses `NaN`, which Postgres takes as larger than every number and
    -- no `Decimal` holds.
    value numeric(20, 2) NOT NULL CHECK (value >= 0 AND value < 1e18),
    archived_at timestamptz NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- The rule of `limits::may_archive_investment`: no route reads an archived investment, so what
    -- it held would be lost to its person.
    CONSTRAINT investments_archived_holds_nothing_check
        CHECK (archived_at IS NULL OR quantity = 0),
    -- What a movement's key references. `id` is unique alone.
    UNIQUE (id, user_id)
);

-- The list reads a person's active investments oldest first, then by id, and a create counts them
-- under the person's lock: both read this index alone, which an investment leaves once archived,
-- so that the archived ones a person piles up never slow either.
CREATE INDEX investments_user_id_active_idx ON barras.investments (user_id, created_at, id)
    WHERE archived_at IS NULL;

CREATE TABLE barras.investment_movements (
    id uuid PRIMARY KEY,
    investment_id uuid NOT NULL,
    -- Its investment's person, kept beside it so that a person's latest activity across all their
    -- investments reads one index.
    user_id uuid NOT NULL,
    -- The codes of `MovementKind`, as a CHECK for the same reason as `investments.class`.
    kind text NOT NULL
        CHECK (
            kind IN (
                'buy', 'sell', 'price_update', 'dividend', 'deposit', 'withdrawal', 'interest'
            )
        ),
    -- When it happened, as the person says. No earlier than 1900 in Bogotá, the rule of capital's
    -- `movement_date` (BAR-24 plan R2); that it is not in the future only the clock can judge. The
    -- year 9999 is the last an `OffsetDateTime` holds: a later one, or `infinity`, would fail every
    -- read of its investment's movements.
    occurred_at timestamptz NOT NULL
        CHECK (
            occurred_at >= '1900-01-01 00:00:00-05' AND occurred_at < '10000-01-01 00:00:00+00'
        ),
    -- The bounds of `Quantity` and `UnitPrice`, for the reason `investments.quantity` gives.
    quantity numeric(38, 18) NULL
        CHECK (quantity > 0)
        CONSTRAINT investment_movements_quantity_bounds_check CHECK (
            quantity < 1e18
            AND quantity * power(10::numeric, min_scale(quantity)) < 1e28
        ),
    unit_price numeric(38, 18) NULL
        CHECK (unit_price >= 0)
        CONSTRAINT investment_movements_unit_price_bounds_check CHECK (
            unit_price < 1e18
            AND unit_price * power(10::numeric, min_scale(unit_price)) < 1e28
        ),
    -- Money, at two places (ADR-0008): the rule of `Amount::new`, bounded as `investments.value` is.
    amount numeric(20, 2) NULL CHECK (amount > 0 AND amount < 1e18),
    created_at timestamptz NOT NULL,
    -- The figures each kind carries, the shapes of `MovementFigures`, no more and no less: a trade
    -- its quantity and its unit price, a price update its unit price, and the kinds of cash their
    -- amount. Named, since it spans four columns, so that a test can tell it from their own CHECKs.
    CONSTRAINT investment_movements_figures_fit_kind_check
        CHECK (
            (quantity IS NOT NULL) = (kind IN ('buy', 'sell'))
            AND (unit_price IS NOT NULL) = (kind IN ('buy', 'sell', 'price_update'))
            AND (amount IS NOT NULL) = (kind IN ('dividend', 'deposit', 'withdrawal', 'interest'))
        ),
    -- A movement is a part of its investment's history, and goes with it. The key is the pair, so
    -- that a movement is never of another person than its investment's. A person's movements go with
    -- their investments: a `user_id` that referenced `barras.users` too would only add a scan of
    -- this whole table to a person's deletion, since the index on `user_id` below is partial.
    FOREIGN KEY (investment_id, user_id)
        REFERENCES barras.investments (id, user_id) ON DELETE CASCADE
);

-- The page of an investment's movements reads this index backwards, newest first, from the
-- cursor's `(occurred_at, id)` on; the replay reads every movement of the investment through it.
CREATE INDEX investment_movements_investment_id_occurred_at_idx
    ON barras.investment_movements (investment_id, occurred_at, id);

-- A person's latest activity, across all their investments. Partial, since a price update is not
-- activity: a person who updates prices daily would otherwise put hundreds of them before the last
-- buy, and each read would walk past them.
CREATE INDEX investment_movements_user_id_activity_idx
    ON barras.investment_movements (user_id, occurred_at DESC, id DESC)
    WHERE kind <> 'price_update';

COMMENT ON TABLE barras.investments IS
    'What a person has invested in: one row per investment, archived ones included.';
COMMENT ON COLUMN barras.investments.name IS
    'The name the person gives the investment.';
COMMENT ON COLUMN barras.investments.class IS
    'A code of AssetClass, fixed at the creation; it decides the kinds of movement the investment takes.';
COMMENT ON COLUMN barras.investments.institution IS
    'The bank, exchange or broker that holds the investment, a code of Institution.';
COMMENT ON COLUMN barras.investments.quantity IS
    'What the person holds, as the movements leave it: units of a crypto or a stock, or money in the investment''s currency for a bank product; never below 0.';
COMMENT ON COLUMN barras.investments.last_price IS
    'The unit price of the latest movement that carries one, in the investment''s currency; 1 for a bank product, null while no movement carries one.';
COMMENT ON COLUMN barras.investments.value IS
    'The quantity times the last price, rounded to the cent, in the investment''s currency; 0 with no last price.';
COMMENT ON COLUMN barras.investments.archived_at IS
    'When the person archived the investment; null while it is active. An archived investment is never listed or counted.';
COMMENT ON TABLE barras.investment_movements IS
    'The dated events of each investment. A movement is never edited: one recorded by mistake is deleted.';
COMMENT ON COLUMN barras.investment_movements.user_id IS
    'The person of the movement''s investment.';
COMMENT ON COLUMN barras.investment_movements.kind IS
    'A code of MovementKind; it decides which of quantity, unit_price and amount the movement carries.';
COMMENT ON COLUMN barras.investment_movements.occurred_at IS
    'When it happened, as the person says; created_at is when they recorded it.';
COMMENT ON COLUMN barras.investment_movements.quantity IS
    'The units bought or sold; null for every other kind.';
COMMENT ON COLUMN barras.investment_movements.unit_price IS
    'The price of one unit, in the investment''s currency; null for the kinds of cash.';
COMMENT ON COLUMN barras.investment_movements.amount IS
    'The money of a dividend, a deposit, a withdrawal or interest, in the investment''s currency; null for every other kind.';

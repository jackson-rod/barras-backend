-- The currencies a person may show their money in, and pick for their income and fixed expenses
-- (BAR-96 spec §3.8, §3.15). Reference data every environment needs, so a migration writes it,
-- never a seed (ADR-0030); `int_settings` keeps it equal to `CURRENCIES`, the list in code.

CREATE TABLE barras.currencies (
    -- The ISO 4217 code, the one shape `Currency::new` reads: a write that skips the domain
    -- cannot list a code that no read of a setting could then turn into a currency.
    code text PRIMARY KEY CHECK (code ~ '^[A-Z]{3}$'),
    -- The order the app shows the list in, from 1.
    position smallint NOT NULL UNIQUE
);

INSERT INTO barras.currencies (code, position) VALUES
    ('COP', 1),
    ('USD', 2),
    ('EUR', 3),
    ('VES', 4);

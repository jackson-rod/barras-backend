-- The period over which Home shows the change of a person's capital, which they set in the menu
-- (BAR-97 spec §3.13, §3.21). Null for the rows there are already, and for a person who sets none.

ALTER TABLE barras.user_settings
    ADD COLUMN home_period text NULL
        -- The codes of `HomePeriod` (ADR-0042), as a CHECK rather than an enum type, for the
        -- reason `language` gives. Named, so that a migration that changes the codes drops it by a
        -- name this file states.
        CONSTRAINT user_settings_home_period_check CHECK (
            home_period IN ('one_day', 'seven_days', 'thirty_days')
        );

COMMENT ON COLUMN barras.user_settings.home_period IS
    'The period of Home''s change the person set; null for the default, one day.';

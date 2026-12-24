-- The person's time zone, by which a transaction falls in a month (BAR-43 spec §3.5). The app sends
-- the phone's. Null for the rows there are already, and for a person whose app has sent none.

ALTER TABLE barras.user_settings
    ADD COLUMN time_zone text NULL
        -- The shape of the kernel's `TimeZone` alone. Whether the name exists is asked of
        -- `pg_timezone_names` when it is saved: a CHECK cannot read a view, and a name that a
        -- later release of the time zone data drops must not make its row invalid.
        CONSTRAINT user_settings_time_zone_check CHECK (
            time_zone ~ '^[A-Za-z0-9_+/-]{1,64}$'
        );

COMMENT ON COLUMN barras.user_settings.time_zone IS
    'The IANA name of the time zone the person''s months are counted in; null for the default, America/Bogota.';

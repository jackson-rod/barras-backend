-- The demo user (BAR-14 spec §2, §4; BAR-15 plan, R11): `demo@barras.test`, a trader who signs
-- in with an email code and has accepted `draft-1`. Local development data alone: seeds never
-- reach production, so reference data such as the role and the consent's text come from
-- migrations (ADR-0030). The id is a fixed UUID v7, so that every reset makes the same user.
-- Each insert skips a row that exists, so that `just db-seed` can run again.
INSERT INTO barras.users (id, email, role, created_at)
VALUES ('01a26cb3-0000-7000-8000-00000000de30', 'demo@barras.test', 'trader', now())
ON CONFLICT DO NOTHING;

INSERT INTO barras.user_identities (provider, subject, user_id, email, created_at)
VALUES ('email', 'demo@barras.test', '01a26cb3-0000-7000-8000-00000000de30', 'demo@barras.test',
        now())
ON CONFLICT DO NOTHING;

-- `draft-1` is found by its kind and its name, since its migration draws its id. A subquery that
-- finds nothing gives null, which the column refuses: the seed fails rather than leave the user
-- without a consent.
INSERT INTO barras.user_consents (user_id, consent_version_id, accepted_at)
VALUES ('01a26cb3-0000-7000-8000-00000000de30',
        (SELECT id FROM barras.consent_versions
         WHERE kind = 'data_processing' AND name = 'draft-1'),
        now())
ON CONFLICT DO NOTHING;

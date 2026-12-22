-- The permissions of markets, news and indicators (BAR-33): reading the catalog, quotes, charts
-- and trends, changing the user's own watchlist and alerts, reading the headlines, and reading the
-- economic indicators and the rates, which the role `trader` grants. The kernel's `Permission`
-- and `Role::permissions` are the authority; this is reference data every environment needs, so
-- a migration writes it, never a seed (ADR-0030), and `int_permissions` keeps the two equal
-- (ADR-0010).

INSERT INTO barras.permissions (name) VALUES
    ('markets:read'),
    ('markets:write'),
    ('news:read'),
    ('indicators:read');

INSERT INTO barras.role_permissions (role, permission) VALUES
    ('trader', 'markets:read'),
    ('trader', 'markets:write'),
    ('trader', 'news:read'),
    ('trader', 'indicators:read');

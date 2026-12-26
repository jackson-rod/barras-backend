-- The permissions of goals (BAR-51), which the role `trader` grants. The kernel's `Permission` and
-- `Role::permissions` are the authority; this is reference data every environment needs, so a
-- migration writes it, never a seed (ADR-0030), and `int_permissions` keeps the two equal
-- (ADR-0010).

INSERT INTO barras.permissions (name) VALUES ('goals:read'), ('goals:write');

INSERT INTO barras.role_permissions (role, permission) VALUES
    ('trader', 'goals:read'),
    ('trader', 'goals:write');

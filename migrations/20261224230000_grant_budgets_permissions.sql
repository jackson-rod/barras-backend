-- The permissions of budgets (BAR-45), which the role `trader` grants. The kernel's `Permission` and
-- `Role::permissions` are the authority; this is reference data every environment needs, so a
-- migration writes it, never a seed (ADR-0030), and `int_permissions` keeps the two equal
-- (ADR-0010).

INSERT INTO barras.permissions (name) VALUES ('budgets:read'), ('budgets:write');

INSERT INTO barras.role_permissions (role, permission) VALUES
    ('trader', 'budgets:read'),
    ('trader', 'budgets:write');

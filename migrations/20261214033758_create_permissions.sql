-- The permission catalog (BAR-17) and the permissions each role grants. The kernel's `Permission`
-- and `Role::permissions` are the authority; this is reference data every environment needs, so
-- a migration writes it, never a seed (ADR-0030), and `int_permissions` keeps the two equal. No
-- request reads these tables: the access token carries the role, and the code decides (ADR-0010).

-- Each permission by its stable code (`Permission::code`).
CREATE TABLE barras.permissions (
    name text PRIMARY KEY
);

CREATE TABLE barras.role_permissions (
    role text NOT NULL REFERENCES barras.roles (name),
    permission text NOT NULL REFERENCES barras.permissions (name),
    PRIMARY KEY (role, permission)
);

INSERT INTO barras.permissions (name) VALUES ('account:read'), ('account:write');

INSERT INTO barras.role_permissions (role, permission) VALUES
    ('trader', 'account:read'),
    ('trader', 'account:write');

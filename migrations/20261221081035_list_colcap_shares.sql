-- The shares of the catalog (BAR-33 plan R2, S8): the 22 species of the COLCAP in force since
-- 2026-12-01, as the holdings of the iShares COLCAP fund of 2026-12-18 list them. Each is priced in
-- pesos and has no source until a licence is bought (ADR-0051). Reference data every environment
-- needs, so a migration writes it, never a seed (ADR-0030); its ids and its time of listing are
-- fixed, so every database holds the same rows.

INSERT INTO barras.instruments (id, symbol, name, class, currency, listed_at)
VALUES
    ('01a295e5-e000-7000-8000-0000000a0101', 'CIBEST', 'Grupo Cibest', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0102', 'PFCIBEST', 'Grupo Cibest Preferencial', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0103', 'ISA', 'Interconexión Eléctrica', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0104', 'GRUPOSURA', 'Grupo Sura', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0105', 'PFGRUPSURA', 'Grupo Sura Preferencial', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0106', 'ECOPETROL', 'Ecopetrol', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0107', 'GEB', 'Grupo Energía Bogotá', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0108', 'GRUPOARGOS', 'Grupo Argos', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0109', 'PFGRUPOARG', 'Grupo Argos Preferencial', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0110', 'CEMARGOS', 'Cementos Argos', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0111', 'PFDAVIGRP', 'Davivienda Group Preferencial', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0112', 'PFAVAL', 'Grupo Aval Preferencial', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0113', 'PEI', 'Patrimonio Estrategias Inmobiliarias', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0114', 'CELSIA', 'Celsia', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0115', 'MINEROS', 'Mineros', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0116', 'CORFICOLCF', 'Corficolombiana', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0117', 'PFCORFICOL', 'Corficolombiana Preferencial', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0118', 'GRUBOLIVAR', 'Grupo Bolívar', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0119', 'BOGOTA', 'Banco de Bogotá', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0120', 'TERPEL', 'Terpel', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0121', 'EXITO', 'Grupo Éxito', 'stocks', 'COP', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0122', 'PROMIGAS', 'Promigas', 'stocks', 'COP', '2026-12-21 00:00:00+00');

-- The names a person may type for a share, lower case and without accents. A species and its
-- preferred share take the same names.
INSERT INTO barras.instrument_aliases (instrument_id, alias)
VALUES
    ('01a295e5-e000-7000-8000-0000000a0101', 'grupo cibest'),
    ('01a295e5-e000-7000-8000-0000000a0101', 'cibest'),
    ('01a295e5-e000-7000-8000-0000000a0101', 'bancolombia'),
    ('01a295e5-e000-7000-8000-0000000a0102', 'grupo cibest'),
    ('01a295e5-e000-7000-8000-0000000a0102', 'cibest'),
    ('01a295e5-e000-7000-8000-0000000a0102', 'bancolombia'),
    ('01a295e5-e000-7000-8000-0000000a0103', 'interconexion electrica'),
    ('01a295e5-e000-7000-8000-0000000a0103', 'grupo isa'),
    ('01a295e5-e000-7000-8000-0000000a0104', 'grupo sura'),
    ('01a295e5-e000-7000-8000-0000000a0104', 'grupo suramericana'),
    ('01a295e5-e000-7000-8000-0000000a0105', 'grupo sura'),
    ('01a295e5-e000-7000-8000-0000000a0105', 'grupo suramericana'),
    ('01a295e5-e000-7000-8000-0000000a0106', 'ecopetrol'),
    ('01a295e5-e000-7000-8000-0000000a0107', 'grupo energia bogota'),
    ('01a295e5-e000-7000-8000-0000000a0107', 'grupo energia de bogota'),
    ('01a295e5-e000-7000-8000-0000000a0108', 'grupo argos'),
    ('01a295e5-e000-7000-8000-0000000a0109', 'grupo argos'),
    ('01a295e5-e000-7000-8000-0000000a0110', 'cementos argos'),
    ('01a295e5-e000-7000-8000-0000000a0111', 'davivienda'),
    ('01a295e5-e000-7000-8000-0000000a0112', 'grupo aval'),
    ('01a295e5-e000-7000-8000-0000000a0113', 'patrimonio estrategias inmobiliarias'),
    ('01a295e5-e000-7000-8000-0000000a0114', 'celsia'),
    ('01a295e5-e000-7000-8000-0000000a0116', 'corficolombiana'),
    ('01a295e5-e000-7000-8000-0000000a0117', 'corficolombiana'),
    ('01a295e5-e000-7000-8000-0000000a0118', 'grupo bolivar'),
    ('01a295e5-e000-7000-8000-0000000a0119', 'banco de bogota'),
    ('01a295e5-e000-7000-8000-0000000a0120', 'terpel'),
    ('01a295e5-e000-7000-8000-0000000a0121', 'grupo exito'),
    ('01a295e5-e000-7000-8000-0000000a0121', 'almacenes exito'),
    ('01a295e5-e000-7000-8000-0000000a0122', 'promigas');

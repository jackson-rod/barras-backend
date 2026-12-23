-- The headlines of a fresh local database, 12 of them, so that Lite, which gets 8, is told there are
-- more (BAR-37 plan R8, task 7). Local development data alone: seeds never reach production
-- (ADR-0030).
-- Every title and every link is invented, and each title says that it is an example: none is an
-- article of El Espectador, and its site answers none of these links. They carry its name and its
-- host because the tables' CHECKs take no other.
-- The dates go back from the run's, the newest half an hour before it, so that the news look fresh.
-- The tags are those the job's rule gives each title, which names an instrument by one of its
-- aliases; the instruments are those the migrations list, by their fixed ids.
-- A headline kept already is left as it is, its date and its tags too, so that `just db-seed` can run
-- again.
WITH kept AS (
    INSERT INTO barras.headlines (id, source, title, link, section, published_at, fetched_at)
    SELECT demo.id, 'el_espectador', 'Titular de ejemplo: ' || demo.title,
           'https://www.elespectador.com/economia/titular-de-ejemplo-' || demo.slug || '/',
           'economia', now() - demo.age, now()
    FROM (VALUES
        ('01a26cb3-0000-7000-8000-0000000e0001'::uuid,
         'cómo se lee la gráfica de Bitcóin', 'grafica-de-bitcoin', interval '30 minutes'),
        ('01a26cb3-0000-7000-8000-0000000e0002',
         'qué mirar en un presupuesto del mes', 'presupuesto-del-mes', '2 hours'),
        ('01a26cb3-0000-7000-8000-0000000e0003',
         'así se ve una noticia que nombra a Ecopetrol', 'ecopetrol', '4 hours'),
        ('01a26cb3-0000-7000-8000-0000000e0004',
         '¿qué es la TRM y dónde se consulta?', 'que-es-la-trm', '7 hours'),
        ('01a26cb3-0000-7000-8000-0000000e0005',
         'Bitcoin y Ethereum, dos nombres en un mismo título', 'dos-criptomonedas', '11 hours'),
        ('01a26cb3-0000-7000-8000-0000000e0006',
         'cinco preguntas sobre el ahorro', 'preguntas-sobre-el-ahorro', '16 hours'),
        ('01a26cb3-0000-7000-8000-0000000e0007',
         'así se ve una noticia que nombra a Grupo Sura', 'grupo-sura', '1 day'),
        ('01a26cb3-0000-7000-8000-0000000e0008',
         'qué significa la inflación anual', 'inflacion-anual', '1 day 6 hours'),
        ('01a26cb3-0000-7000-8000-0000000e0009',
         'palabras para entender un CDT', 'entender-un-cdt', '2 days'),
        ('01a26cb3-0000-7000-8000-0000000e0010',
         'así se ve una noticia que nombra a Solana', 'solana', '3 days'),
        ('01a26cb3-0000-7000-8000-0000000e0011',
         'la diferencia entre una acción y un bono', 'accion-y-bono', '4 days'),
        ('01a26cb3-0000-7000-8000-0000000e0012',
         'cómo se anota un gasto fijo', 'gasto-fijo', '6 days')
    ) AS demo (id, title, slug, age)
    ON CONFLICT DO NOTHING
    RETURNING id
)
INSERT INTO barras.headline_instruments (headline_id, instrument_id)
SELECT kept.id, tag.instrument_id
FROM kept
JOIN (VALUES
    -- Bitcoin.
    ('01a26cb3-0000-7000-8000-0000000e0001'::uuid, '01a295e5-e000-7000-8000-0000000a0001'::uuid),
    -- Ecopetrol.
    ('01a26cb3-0000-7000-8000-0000000e0003', '01a295e5-e000-7000-8000-0000000a0106'),
    -- Bitcoin and Ethereum.
    ('01a26cb3-0000-7000-8000-0000000e0005', '01a295e5-e000-7000-8000-0000000a0001'),
    ('01a26cb3-0000-7000-8000-0000000e0005', '01a295e5-e000-7000-8000-0000000a0003'),
    -- Grupo Sura's two shares, the common and the preferred one.
    ('01a26cb3-0000-7000-8000-0000000e0007', '01a295e5-e000-7000-8000-0000000a0104'),
    ('01a26cb3-0000-7000-8000-0000000e0007', '01a295e5-e000-7000-8000-0000000a0105'),
    -- Solana.
    ('01a26cb3-0000-7000-8000-0000000e0010', '01a295e5-e000-7000-8000-0000000a0004')
) AS tag (headline_id, instrument_id) ON tag.headline_id = kept.id;

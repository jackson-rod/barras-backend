-- Publishes `draft-1`, the development text of the consent to the processing of personal data
-- (BAR-14 spec §3.1). It must not reach production: the legal text replaces it before launch, as
-- a new version in a migration of its own. The text is in Spanish, the language the app shows.
-- The hash is computed from the text here, as the table's CHECK requires (BAR-15 plan, R11).
INSERT INTO barras.consent_versions (id, kind, name, text, text_sha256, published_at)
SELECT uuidv7(), 'data_processing', 'draft-1', draft.text,
       sha256(convert_to(draft.text, 'UTF8')), now()
FROM (VALUES (
    'Texto de desarrollo: no es el texto legal de Barras y no se usa en producción. '
    'Al continuar, autorizo a Barras a tratar mis datos personales, mi correo electrónico y lo '
    'que registre en la app, para crear mi cuenta, permitirme iniciar sesión y prestarme el '
    'servicio, conforme a la Ley 1581 de 2012. Puedo conocer, actualizar, rectificar y suprimir '
    'mis datos, y revocar esta autorización, desde la app.'
)) AS draft (text);

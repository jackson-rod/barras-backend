-- The CHECK that 20270101120000 widened and added NOT VALID (BAR-57 plan R5). In a migration, and so a
-- transaction, of its own: it reads the whole table under a lock that stops no read and no write.
ALTER TABLE barras.record_claims VALIDATE CONSTRAINT record_claims_kind_check;

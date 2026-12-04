-- A customer that is a business. Its registered name is kept in `last_name`, so that every list,
-- search and export shows it as it shows anyone.
ALTER TABLE clients ADD COLUMN is_company INTEGER NOT NULL DEFAULT 0;
ALTER TABLE clients ADD COLUMN contact_name TEXT;
ALTER TABLE clients ADD COLUMN siren TEXT;
ALTER TABLE clients ADD COLUMN vat_number TEXT;

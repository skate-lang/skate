-- The back office's tables, and the trigger that tells every listener
-- when the flags change: the app's own writes, a migration and a
-- hand-typed UPDATE all count.
DROP TABLE IF EXISTS flags, orders, jobs;
DROP FUNCTION IF EXISTS tell_flags_changed;

CREATE TABLE flags (new_checkout boolean NOT NULL, banner text);
INSERT INTO flags VALUES (false, NULL);
CREATE TABLE orders (id bigserial PRIMARY KEY, item text NOT NULL, checkout text NOT NULL);
CREATE TABLE jobs (id bigserial PRIMARY KEY, kind text NOT NULL, order_id bigint NOT NULL);

CREATE FUNCTION tell_flags_changed() RETURNS trigger AS $$
BEGIN PERFORM pg_notify('flags_changed', ''); RETURN NULL; END $$ LANGUAGE plpgsql;
CREATE TRIGGER flags_changed AFTER INSERT OR UPDATE OR DELETE ON flags
    FOR EACH STATEMENT EXECUTE FUNCTION tell_flags_changed();

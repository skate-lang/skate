-- The imports, and the batches of each still to work: a batch is a
-- job, taken by whichever process gets to it first.
DROP TABLE IF EXISTS imports, batches;

CREATE TABLE imports (id bigserial PRIMARY KEY, total integer NOT NULL, done integer NOT NULL DEFAULT 0);
CREATE TABLE batches (id bigserial PRIMARY KEY, import_id bigint NOT NULL, size integer NOT NULL);

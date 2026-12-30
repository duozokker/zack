SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- Fold before the dictionary checks its stop words, including ещё and всё.
CREATE OR REPLACE FUNCTION zack_russian_text(body text) RETURNS text
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT translate(body,'ёЁ','еЕ')
$$;

-- Russian also reads Latin words as English. Keep its positions separate so
-- an English query scores a mixed text exactly as it did before.
CREATE OR REPLACE FUNCTION zack_russian(body text) RETURNS tsvector
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE WHEN body ~ '[А-Яа-яЁё]' THEN to_tsvector('russian',zack_russian_text(body)) ELSE ''::tsvector END
$$;
ALTER TABLE search_documents ADD COLUMN IF NOT EXISTS ts_ru tsvector NOT NULL DEFAULT ''::tsvector;
CREATE OR REPLACE FUNCTION zack_index_russian() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.ts_ru := zack_russian(NEW.title||' '||NEW.normalized_text);
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION zack_search_terms(d search_documents) RETURNS SETOF text
LANGUAGE sql STABLE AS $$
    SELECT 'w' || word FROM unnest(tsvector_to_array(d.ts_multi)) word
    UNION SELECT 'w' || word FROM unnest(tsvector_to_array(d.ts_ru)) word
    UNION SELECT 'w' || word FROM unnest(tsvector_to_array(d.search)) word
    UNION SELECT 't' || gram FROM unnest(show_trgm(lower(d.title)||' '||d.normalized_text)) gram
    UNION SELECT 'h' || gram FROM unnest(show_trgm(lower(d.title))) gram
$$;

-- Existing documents need only the new words. Leave passages and revisions alone.
ALTER TABLE search_documents NO FORCE ROW LEVEL SECURITY;
ALTER TABLE search_postings NO FORCE ROW LEVEL SECURITY;
WITH changed AS (
    UPDATE search_documents SET ts_ru=zack_russian(title||' '||normalized_text)
    WHERE ts_ru=''::tsvector AND (title ~ '[А-Яа-яЁё]' OR normalized_text ~ '[А-Яа-яЁё]')
    RETURNING workspace_id,id,ts_ru,ts_multi,search
)
INSERT INTO search_postings
    SELECT d.workspace_id,d.id,'w'||word FROM changed d
    CROSS JOIN LATERAL (
        SELECT unnest(tsvector_to_array(d.ts_ru))
        EXCEPT SELECT unnest(tsvector_to_array(d.ts_multi))
        EXCEPT SELECT unnest(tsvector_to_array(d.search))
    ) added(word) WHERE d.ts_ru <> ''::tsvector;
ALTER TABLE search_postings FORCE ROW LEVEL SECURITY;
ALTER TABLE search_documents FORCE ROW LEVEL SECURITY;

CREATE OR REPLACE TRIGGER index_russian BEFORE INSERT OR UPDATE OF title,normalized_text,ts_ru
    ON search_documents FOR EACH ROW EXECUTE FUNCTION zack_index_russian();

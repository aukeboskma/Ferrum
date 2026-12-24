CREATE TABLE hmi_package (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    title        text NOT NULL,
    message      text NOT NULL DEFAULT '',
    important    boolean NOT NULL DEFAULT false,
    status       text NOT NULL DEFAULT 'open' CHECK (status IN
                 ('open', 'in_review', 'approved', 'published', 'rolled_back', 'discarded')),
    rev          integer NOT NULL DEFAULT 1,
    authors      text[] NOT NULL,
    created_by   text NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    changed_at   timestamptz NOT NULL DEFAULT now(),
    submitted_by text,
    approved_by  text,
    published_by text,
    published_at timestamptz
);
COMMENT ON TABLE hmi_package IS 'Changes to several visuals that are tested, approved and published together';
COMMENT ON COLUMN hmi_package.message IS 'What the operators get to read when it is published';
COMMENT ON COLUMN hmi_package.authors IS 'Everybody who worked on it; they may not be the one who approves';
CREATE TABLE hmi_package_item (
    package_id bigint NOT NULL REFERENCES hmi_package ON DELETE CASCADE,
    kind       text NOT NULL,
    name       text NOT NULL,
    version    text,
    previous   text,
    note       text NOT NULL DEFAULT '',
    active     boolean NOT NULL DEFAULT true,
    PRIMARY KEY (package_id, kind, name)
);
COMMENT ON COLUMN hmi_package_item.version IS 'Fixed when the package goes for approval; before that the newest version counts';
COMMENT ON COLUMN hmi_package_item.previous IS 'What operators had before it was published, to go back to';
-- A visual has one line of versions, so it can only be in one package at a time.
CREATE UNIQUE INDEX hmi_package_one ON hmi_package_item (kind, name) WHERE active;
CREATE TABLE hmi_package_event (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    package_id bigint NOT NULL REFERENCES hmi_package ON DELETE CASCADE,
    at         timestamptz NOT NULL DEFAULT now(),
    user_name  text NOT NULL,
    action     text NOT NULL,
    comment    text NOT NULL DEFAULT ''
);
CREATE INDEX hmi_package_event_package ON hmi_package_event (package_id, id);
CREATE TABLE hmi_package_setting (
    one        boolean PRIMARY KEY DEFAULT true CHECK (one),
    four_eyes  boolean NOT NULL,
    changed_by text NOT NULL,
    changed_at timestamptz NOT NULL DEFAULT now()
);
-- The version of every visual that somebody sees: the released one (pkg NULL), or with
-- those of a package laid over it.
CREATE FUNCTION hmi_released(pkg bigint) RETURNS TABLE (kind text, name text, version text)
LANGUAGE sql STABLE AS $$
    SELECT r.kind, r.name, r.version FROM hmi_release r
     WHERE pkg IS NULL OR NOT EXISTS (SELECT 1 FROM hmi_package_item i
            WHERE i.package_id = pkg AND i.kind = r.kind AND i.name = r.name)
    UNION ALL
    SELECT i.kind, i.name, coalesce(i.version, (
            SELECT format('%s.%s.%s', d.major, d.minor, d.patch) FROM hmi_doc d
             WHERE d.kind = i.kind AND d.name = i.name
             ORDER BY d.major DESC, d.minor DESC, d.patch DESC LIMIT 1))
      FROM hmi_package_item i WHERE i.package_id = pkg
$$;

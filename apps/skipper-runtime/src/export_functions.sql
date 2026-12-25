-- Values the way another historian gives them: every stored one, only changes, at fixed moments
-- or averaged. They read the views, so an account needs no other rights. The values at fixed
-- moments and the averages are those of the screen `/query` (`export/series.rs`).

-- needs: tag
-- `tags`: names with a comma between them; % stands for any text.
CREATE OR REPLACE FUNCTION export.find_tags(tags text) RETURNS TABLE (tag_id integer, tag varchar)
LANGUAGE sql STABLE AS $$
    SELECT t.tag_id, t.tag FROM export.tag t
     WHERE t.tag LIKE ANY (SELECT replace(replace(btrim(p), '\', '\\'), '_', '\_') FROM unnest(string_to_array(tags, ',')) p)
     ORDER BY t.tag
$$;

-- needs: tag
-- The start of the interval that `t` is in; a day starts at midnight on the clock of the session.
CREATE OR REPLACE FUNCTION export.interval_start(t timestamptz, every interval) RETURNS timestamptz
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN every = interval '1 day' THEN date_trunc('day', t)
                ELSE to_timestamp(floor(extract(epoch FROM t) / extract(epoch FROM every)) * extract(epoch FROM every)) END
$$;

-- needs: tag
CREATE OR REPLACE FUNCTION export.intervals(from_ts timestamptz, to_ts timestamptz, every interval)
RETURNS TABLE (starts timestamptz, ends timestamptz)
LANGUAGE plpgsql STABLE AS $$
DECLARE
    step interval := CASE WHEN every = interval '1 day' THEN interval '1 day' ELSE make_interval(secs => extract(epoch FROM every)) END;
BEGIN
    IF every IS NULL OR every < interval '1 second' OR every > interval '1 day' OR extract(epoch FROM every) % 1 <> 0 THEN
        RAISE EXCEPTION 'interval: whole seconds, from 1 second to 1 day';
    END IF;
    IF from_ts IS NULL OR to_ts IS NULL OR from_ts >= to_ts THEN
        RAISE EXCEPTION 'the period is empty';
    END IF;
    IF extract(epoch FROM to_ts - from_ts) / extract(epoch FROM every) > 5000000 THEN
        RAISE EXCEPTION 'more than 5 million intervals: take a shorter period or a longer interval';
    END IF;
    RETURN QUERY SELECT g, g + step FROM generate_series(export.interval_start(from_ts, every), to_ts, step) g WHERE g < to_ts;
END $$;

-- needs: tag, sample
CREATE OR REPLACE FUNCTION export.full(tags text, from_ts timestamptz, to_ts timestamptz)
RETURNS TABLE (tag varchar, ts timestamptz, ts_utc timestamp, value double precision, value_text varchar, quality smallint, good integer)
LANGUAGE plpgsql STABLE SET plan_cache_mode = force_custom_plan AS $$
DECLARE
    t record;
BEGIN
    FOR t IN SELECT * FROM export.find_tags(tags) LOOP
        RETURN QUERY
        SELECT m.tag, m.ts, m.ts_utc, m.value, m.value_text, m.quality, m.good
          FROM export.measurement m
         WHERE m.tag_id = t.tag_id AND m.ts >= from_ts AND m.ts < to_ts
         ORDER BY m.ts;
    END LOOP;
END $$;

-- needs: tag, sample
-- What was in force at `from_ts` comes first, with that time.
CREATE OR REPLACE FUNCTION export.delta(tags text, from_ts timestamptz, to_ts timestamptz)
RETURNS TABLE (tag varchar, ts timestamptz, ts_utc timestamp, value double precision, value_text varchar, quality smallint, good integer)
LANGUAGE plpgsql STABLE SET plan_cache_mode = force_custom_plan AS $$
DECLARE
    t record;
BEGIN
    FOR t IN SELECT * FROM export.find_tags(tags) LOOP
        RETURN QUERY
        WITH p AS (
            (SELECT from_ts AS at, m.value, m.value_text, m.quality, m.good FROM export.measurement m
              WHERE m.tag_id = t.tag_id AND m.ts < from_ts ORDER BY m.ts DESC LIMIT 1)
            UNION ALL
            SELECT m.ts, m.value, m.value_text, m.quality, m.good FROM export.measurement m
             WHERE m.tag_id = t.tag_id AND m.ts >= from_ts AND m.ts < to_ts),
        c AS (
            SELECT p.*, row_number() OVER w AS n,
                   (p.value, p.value_text, p.quality) IS DISTINCT FROM
                   (lag(p.value) OVER w, lag(p.value_text) OVER w, lag(p.quality) OVER w) AS changed
              FROM p WINDOW w AS (ORDER BY p.at))
        SELECT t.tag, c.at, c.at AT TIME ZONE 'UTC', c.value, c.value_text, c.quality, c.good
          FROM c WHERE c.changed OR c.n = 1 ORDER BY c.at;
    END LOOP;
END $$;

-- needs: tag, sample
-- The value in force at the start of every interval; empty while it is not reliable.
CREATE OR REPLACE FUNCTION export.cyclic(tags text, from_ts timestamptz, to_ts timestamptz, every interval)
RETURNS TABLE (tag varchar, ts timestamptz, ts_utc timestamp, value double precision, value_text varchar, quality smallint, good integer)
LANGUAGE plpgsql STABLE SET plan_cache_mode = force_custom_plan AS $$
DECLARE
    t record;
    until timestamptz := least(to_ts, now());
BEGIN
    FOR t IN SELECT * FROM export.find_tags(tags) LOOP
        RETURN QUERY
        WITH p AS (
            (SELECT from_ts AS at, -1 AS kind, NULL::timestamptz AS starts, m.value, m.value_text, m.quality
               FROM export.measurement m
              WHERE m.tag_id = t.tag_id AND m.ts < from_ts ORDER BY m.ts DESC LIMIT 1)
            UNION ALL
            SELECT m.ts, 0, NULL, m.value, m.value_text, m.quality FROM export.measurement m
             WHERE m.tag_id = t.tag_id AND m.ts >= from_ts AND m.ts < until
            UNION ALL
            SELECT greatest(i.starts, from_ts), 1, i.starts, NULL, NULL, NULL FROM export.intervals(from_ts, until, every) i),
        -- Every start of an interval joins the last value before it.
        g AS (SELECT p.*, count(*) FILTER (WHERE p.kind < 1) OVER (ORDER BY p.at, p.kind) AS n FROM p),
        h AS (SELECT g.kind, g.starts, first_value(g.value) OVER w AS value, first_value(g.value_text) OVER w AS value_text,
                     first_value(g.quality) OVER w AS quality
                FROM g WINDOW w AS (PARTITION BY g.n ORDER BY g.at, g.kind))
        SELECT t.tag, h.starts, h.starts AT TIME ZONE 'UTC', CASE WHEN h.quality = 0 THEN h.value END,
               CASE WHEN h.quality = 0 THEN h.value_text END, h.quality, coalesce(h.quality = 0, false)::integer
          FROM h WHERE h.kind = 1 ORDER BY h.starts;
    END LOOP;
END $$;

-- needs: tag, sample
-- Every value counts for as long as it lasted. `good_s`: seconds with a reliable value, so
-- value * good_s / 3600 is the volume of a flow per hour.
CREATE OR REPLACE FUNCTION export.average(tags text, from_ts timestamptz, to_ts timestamptz, every interval)
RETURNS TABLE (tag varchar, ts timestamptz, ts_utc timestamp, value double precision, min double precision, max double precision, good_s double precision)
LANGUAGE plpgsql STABLE SET plan_cache_mode = force_custom_plan AS $$
DECLARE
    t record;
    until timestamptz := least(to_ts, now());
BEGIN
    FOR t IN SELECT * FROM export.find_tags(tags) LOOP
        RETURN QUERY
        WITH p AS (
            (SELECT from_ts AS at, -1 AS kind, NULL::timestamptz AS starts, m.value, m.good
               FROM export.measurement m
              WHERE m.tag_id = t.tag_id AND m.ts < from_ts ORDER BY m.ts DESC LIMIT 1)
            UNION ALL
            SELECT m.ts, 1, NULL, m.value, m.good FROM export.measurement m
             WHERE m.tag_id = t.tag_id AND m.ts >= from_ts AND m.ts < until
            UNION ALL
            SELECT greatest(i.starts, from_ts), 0, i.starts, NULL, NULL FROM export.intervals(from_ts, until, every) i),
        -- Cut at every start of an interval: each piece has one value and is in one interval.
        g AS (SELECT p.*, count(*) FILTER (WHERE p.kind <> 0) OVER w AS n, max(p.starts) OVER w AS bucket,
                     lead(p.at, 1, until) OVER w AS ends
                FROM p WINDOW w AS (ORDER BY p.at, p.kind)),
        h AS (SELECT g.bucket, extract(epoch FROM g.ends - g.at)::double precision AS secs,
                     first_value(CASE WHEN g.good = 1 THEN g.value END) OVER (PARTITION BY g.n ORDER BY g.at, g.kind) AS value
                FROM g)
        SELECT t.tag, h.bucket, h.bucket AT TIME ZONE 'UTC', sum(h.value * h.secs) / nullif(sum(h.secs) FILTER (WHERE h.value IS NOT NULL), 0),
               min(h.value) FILTER (WHERE h.secs > 0), max(h.value) FILTER (WHERE h.secs > 0),
               coalesce(sum(h.secs) FILTER (WHERE h.value IS NOT NULL), 0)
          FROM h WHERE h.bucket IS NOT NULL GROUP BY h.bucket ORDER BY h.bucket;
    END LOOP;
END $$;

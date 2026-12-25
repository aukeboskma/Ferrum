-- needs: tag
CREATE OR REPLACE VIEW export.tag AS
SELECT id AS tag_id, name::varchar AS tag, split_part(name, '.', 1)::varchar AS object,
       data_type::varchar AS data_type, unit::varchar AS unit, description::varchar AS description
  FROM tag;

-- needs: tag, sample
-- Filter on `ts`: that is the column with the index and the partitions.
CREATE OR REPLACE VIEW export.measurement AS
SELECT s.tag_id, t.name::varchar AS tag, split_part(t.name, '.', 1)::varchar AS object, s.ts, s.ts AT TIME ZONE 'UTC' AS ts_utc,
       -- Other databases have no NaN or infinity.
       nullif(nullif(nullif(s.value_num, 'NaN'), 'Infinity'), '-Infinity') AS value,
       (CASE WHEN s.value_text LIKE '''%''' AND length(s.value_text) > 1
             THEN substr(s.value_text, 2, length(s.value_text) - 2) ELSE s.value_text END)::varchar AS value_text,
       s.quality, (s.quality = 0)::integer AS good
  FROM sample s JOIN tag t ON t.id = s.tag_id;

-- needs: backfill_range
CREATE OR REPLACE VIEW export.late_data AS
SELECT id AS late_id, ts_from, ts_to, samples, written_at FROM backfill_range;

-- needs: alarm_occurrence
CREATE OR REPLACE VIEW export.alarm AS
SELECT id AS alarm_id, tag::varchar AS tag, split_part(tag, '.', 1)::varchar AS object,
       alarm::varchar AS alarm, priority, message::varchar AS message, value::varchar AS value,
       raised_at, cleared_at, acked_at, acked_by::varchar AS acked_by, ended_at,
       extract(epoch FROM cleared_at - raised_at)::double precision AS active_s,
       extract(epoch FROM acked_at - raised_at)::double precision AS unacked_s
  FROM alarm_occurrence;

-- needs: event, event_reason, tag
CREATE OR REPLACE VIEW export.event AS
SELECT e.id AS event_id, t.name::varchar AS tag, split_part(t.name, '.', 1)::varchar AS object,
       e.began, e.ended, extract(epoch FROM e.ended - e.began)::double precision AS duration_s,
       r.grp::varchar AS reason_group, r.reason::varchar AS reason, e.comment::varchar AS comment,
       e.filled_by::varchar AS filled_by, e.filled_at, e.changed
  FROM event e JOIN tag t ON t.id = e.tag_id LEFT JOIN event_reason r ON r.id = e.reason_id
 WHERE NOT e.dropped AND coalesce(e.ended, now()) - e.began >= make_interval(secs => e.min_s);

-- needs: batch_event
-- One row per time that a batch ran on a unit, from its start. The same rules as the page Batches.
CREATE OR REPLACE VIEW export.batch AS
SELECT s.id AS batch_key, s.unit::varchar AS unit, s.batch_id::varchar AS batch_id,
       i.work_id::varchar AS work_id, i.product::varchar AS product, i.recipe::varchar AS recipe,
       i.recipe_version::varchar AS recipe_version, s.ts AS started, coalesce(e.ts, n.ts) AS ended,
       extract(epoch FROM coalesce(e.ts, n.ts) - s.ts)::double precision AS duration_s,
       (CASE WHEN e.event = 'abort' THEN 'aborted' WHEN e.ts IS NOT NULL THEN 'done'
             WHEN n.ts IS NOT NULL THEN 'no_end' ELSE 'running' END)::varchar AS status
  FROM batch_event s
  LEFT JOIN LATERAL (
       SELECT x.ts, x.id FROM batch_event x
        WHERE x.batch_id = s.batch_id AND x.unit = s.unit AND x.level = 'batch' AND x.event = 'start'
          AND (x.ts, x.id) > (s.ts, s.id)
        ORDER BY x.ts, x.id LIMIT 1) again ON true
  LEFT JOIN LATERAL (
       SELECT x.ts, x.event FROM batch_event x
        WHERE x.batch_id = s.batch_id AND x.unit = s.unit AND x.level = 'batch'
          AND x.event IN ('end', 'abort') AND (x.ts, x.id) > (s.ts, s.id)
          AND (again.ts IS NULL OR (x.ts, x.id) < (again.ts, again.id))
        ORDER BY x.ts DESC, x.id DESC LIMIT 1) e ON true
  -- Without an end it stopped at the latest when the next batch began on that unit.
  LEFT JOIN LATERAL (
       SELECT x.ts FROM batch_event x
        WHERE e.ts IS NULL AND x.unit = s.unit AND x.level = 'batch' AND x.event = 'start' AND x.ts > s.ts
        ORDER BY x.ts LIMIT 1) n ON true
  -- A PLC writes 0 when there is no work order, product or recipe.
  LEFT JOIN LATERAL (
       SELECT (array_agg(x.work_id ORDER BY x.ts DESC, x.id DESC) FILTER (WHERE btrim(x.work_id) NOT IN ('', '0')))[1] AS work_id,
              (array_agg(x.product ORDER BY x.ts DESC, x.id DESC) FILTER (WHERE btrim(x.product) NOT IN ('', '0')))[1] AS product,
              (array_agg(x.recipe ORDER BY x.ts DESC, x.id DESC) FILTER (WHERE btrim(x.recipe) NOT IN ('', '0')))[1] AS recipe,
              (array_agg(x.recipe_version ORDER BY x.ts DESC, x.id DESC) FILTER (WHERE btrim(x.recipe_version) NOT IN ('', '0')))[1] AS recipe_version
         FROM batch_event x
        WHERE x.batch_id = s.batch_id AND x.unit = s.unit AND (x.ts, x.id) >= (s.ts, s.id)
          AND (again.ts IS NULL OR (x.ts, x.id) < (again.ts, again.id))) i ON true
 WHERE s.level = 'batch' AND s.event = 'start';

-- needs: batch_event
CREATE OR REPLACE VIEW export.batch_step AS
SELECT s.id AS step_key, s.unit::varchar AS unit, s.batch_id::varchar AS batch_id, s.level::varchar AS level,
       s.element::varchar AS element, s.step_no, s.ts AS started, e.ts AS ended,
       extract(epoch FROM e.ts - s.ts)::double precision AS duration_s
  FROM batch_event s
  LEFT JOIN LATERAL (
       SELECT x.ts FROM batch_event x
        WHERE x.batch_id = s.batch_id AND x.unit = s.unit AND (x.ts, x.id) > (s.ts, s.id)
          AND ((x.level = s.level AND x.element = s.element AND x.event IN ('end', 'abort'))
               -- Of steps there is one at a time.
               OR (s.level = 'step' AND x.level = 'step' AND x.event = 'start')
               OR (x.level = 'batch' AND x.event IN ('end', 'abort')))
        ORDER BY x.ts, x.id LIMIT 1) e ON true
 WHERE s.level <> 'batch' AND s.event = 'start';

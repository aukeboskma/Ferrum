# Gegevens ophalen met SQL

Met SQL haal je metingen, alarmen, gebeurtenissen en batches rechtstreeks uit de database van
Skipper: vanuit SQL Server Management Studio, DBeaver, Power BI of een eigen programma. Je kunt niets
stukmaken, want je account mag alleen lezen. Wil je geen SQL schrijven, gebruik dan
[Waarden in een tabel](tables.md).

De beheerder geeft je pc of server toegang en sluit een SQL Server aan. Hoe dat gaat, staat in
[Data for other software](../../data-for-others.md) (Engels).

## Waar je de query typt

- **DBeaver** en andere programma's voor PostgreSQL: typ de voorbeelden zoals ze hier staan.
- **SSMS**: zet de query in `OPENQUERY`, met de naam van de linked server. Elke `'` in de query wordt
  dan `''`, en de `;` aan het eind vervalt:

```sql
SELECT *
  FROM OPENQUERY(SKIPPER, '
       SELECT ts, value, min, max
         FROM export.average(''TA100100.Temp'', current_date - 1, current_date, ''1 hour'')');
```

De taal is die van PostgreSQL, ook binnen `OPENQUERY`. Dus `LIMIT 10` in plaats van `TOP 10`, en
`now() - interval '1 day'` in plaats van `DATEADD`.

## Waarden ophalen

Er zijn vier manieren. Je geeft steeds de tags, het begin en het einde, en bij de laatste twee ook de
stap.

| Functie | Wat je krijgt |
|---|---|
| `export.full(tags, van, tot)` | alles wat is opgeslagen |
| `export.delta(tags, van, tot)` | alleen de regels waarop de waarde of de kwaliteit veranderde, en eerst de waarde die aan het begin gold |
| `export.cyclic(tags, van, tot, stap)` | de waarde op vaste momenten, zoals 10:00, 10:05, 10:10 |
| `export.average(tags, van, tot, stap)` | het gemiddelde, minimum en maximum per stap |

- **Tags**: een of meer namen met een komma ertussen. `%` staat voor een willekeurig stuk tekst:
  `'TA100100.%'` zijn alle tags van die tank.
- **Van en tot**: een tijd zoals `'2026-12-24 06:00'`, of een berekening zoals `now() - interval '8 hours'`.
  `current_date` is vandaag om middernacht. Het einde zelf telt niet mee.
- **Stap**: van `'1 second'` tot `'1 day'`, in hele seconden. Een dag begint om middernacht.

De kolommen:

| Kolom | Betekenis |
|---|---|
| `tag` | naam van de tag |
| `ts` | tijd op de klok in Nederland; bij een stap is dat het begin ervan |
| `ts_utc` | dezelfde tijd in UTC, zonder zomertijd |
| `value` | de waarde; een BOOL is 0 of 1 |
| `value_text` | de waarde van een tag met tekst, zoals een batchnummer (niet bij `average`) |
| `quality`, `good` | `good` is 1 als de waarde betrouwbaar is; `quality` is dan 0 (niet bij `average`) |
| `min`, `max` | laagste en hoogste waarde in de stap (alleen `average`) |
| `good_s` | aantal seconden in de stap met een betrouwbare waarde (alleen `average`) |

Skipper slaat een waarde op als die verandert, en ook zonder verandering af en toe. Reken daarom geen
gemiddelde uit met `avg(value)` over `full` of `delta`: dan telt een waarde van een seconde even zwaar
als een van een uur. `export.average` weegt elke waarde met hoelang hij duurde.

`cyclic` en `average` geven dezelfde uitkomsten als [Waarden in een tabel](tables.md).

## Vergeleken met AVEVA Historian

| `wwRetrievalMode` | In Skipper |
|---|---|
| `Full` | `export.full`, of de view `export.measurement` |
| `Delta` | `export.delta` |
| `Cyclic` | `export.cyclic` |
| `Average` | `export.average`, kolom `value` |
| `Minimum`, `Maximum` | `export.average`, kolommen `min` en `max`; zonder het tijdstip erbij |
| `Integral` | `export.average`, met `value * good_s` |
| `Interpolated`, `BestFit`, `Counter`, `ValueState` | nog niet |

- `wwResolution` heet hier *stap*. In plaats van `wwCycleCount` geef je ook de stap.
- Een stap krijgt de tijd van zijn begin, zoals met `wwTimeStampRule = 'Start'`.
- Skipper houdt een waarde vast tot de volgende. Trekt AVEVA bij een meting een rechte lijn tussen twee
  waarden, dan kan een gemiddelde daar iets anders uitkomen.

## Tabellen

| View | Een regel per | Kolommen |
|---|---|---|
| `export.tag` | tag | `tag_id`, `tag`, `object`, `data_type`, `unit`, `description` |
| `export.measurement` | opgeslagen waarde | `tag_id`, `tag`, `object`, `ts`, `ts_utc`, `value`, `value_text`, `quality`, `good` |
| `export.alarm` | keer dat een alarm kwam | `alarm_id`, `tag`, `object`, `alarm`, `priority`, `message`, `value`, `raised_at`, `cleared_at`, `acked_at`, `acked_by`, `ended_at`, `active_s`, `unacked_s` |
| `export.event` | gebeurtenis, zoals een stilstand | `event_id`, `tag`, `object`, `began`, `ended`, `duration_s`, `reason_group`, `reason`, `comment`, `filled_by`, `filled_at`, `changed` |
| `export.batch` | batch op een unit | `batch_key`, `unit`, `batch_id`, `work_id`, `product`, `recipe`, `recipe_version`, `started`, `ended`, `duration_s`, `status` |
| `export.batch_step` | stap of fase van een batch | `step_key`, `unit`, `batch_id`, `level`, `element`, `step_no`, `started`, `ended`, `duration_s` |
| `export.late_data` | periode waarin waarden later zijn binnengekomen | `late_id`, `ts_from`, `ts_to`, `samples`, `written_at` |

- `status` van een batch is `running`, `done`, `aborted` of `no_end` (het einde is niet gemeld).
- Een lege `ended` of `cleared_at` betekent dat het nog bezig is.
- Kolommen op `_s` zijn seconden.
- Een view bestaat pas als Skipper dat onderdeel gebruikt. Zonder berekende tags is er bijvoorbeeld nog
  geen `export.event`.

## Voorbeelden

Vervang de tags en de periode door die van jullie.

**Welke tags zijn er van een tank?**

```sql
SELECT tag, unit, description
  FROM export.tag
 WHERE tag LIKE 'TA1001%'
 ORDER BY tag;
```

**Wat is de laatste waarde?**

```sql
SELECT ts, value, unit
  FROM export.measurement JOIN export.tag USING (tag_id, tag, object)
 WHERE tag = 'TA100100.Temp' AND ts >= now() - interval '1 hour'
 ORDER BY ts DESC
 LIMIT 1;
```

**Alles wat is opgeslagen in een dienst (Full)**

```sql
SELECT ts, value, quality
  FROM export.full('TA100100.Temp', '2026-12-24 06:00', '2026-12-24 14:00');
```

**Gemiddelde per uur van gisteren**

```sql
SELECT ts, value, min, max
  FROM export.average('TA100100.Temp', current_date - 1, current_date, '1 hour');
```

**Twee tags naast elkaar, elke vijf minuten**

```sql
SELECT ts,
       max(value) FILTER (WHERE tag = 'TA100100.Temp')  AS temperature,
       max(value) FILTER (WHERE tag = 'TA100100.Level') AS level
  FROM export.cyclic('TA100100.Temp, TA100100.Level', now() - interval '8 hours', now(), '5 minutes')
 GROUP BY ts
 ORDER BY ts;
```

**Hoeveel m³ per dag, uit een debiet in m³/h**

```sql
SELECT ts::date AS day, value * good_s / 3600 AS m3
  FROM export.average('FT100100.Flow', current_date - 7, current_date, '1 day')
 ORDER BY ts;
```

**Draaiuren van pompen per dag**

```sql
SELECT tag, ts::date AS day, value * good_s / 3600 AS hours
  FROM export.average('PU100100.Running, PU100200.Running', current_date - 7, current_date, '1 day')
 ORDER BY tag, ts;
```

**Hoe vaak ging een klep open?**

```sql
SELECT ts::date AS day, count(*) AS times
  FROM export.delta('YV100100.Open', current_date - 7, current_date)
 WHERE value = 1 AND ts > current_date - 7
 GROUP BY 1
 ORDER BY 1;
```

**De tien alarmen die het vaakst kwamen**

```sql
SELECT tag, alarm, count(*) AS times, round(avg(active_s)) AS seconds_active
  FROM export.alarm
 WHERE raised_at >= now() - interval '7 days'
 GROUP BY tag, alarm
 ORDER BY times DESC
 LIMIT 10;
```

**Batches van de afgelopen week**

```sql
SELECT unit, batch_id, product, started, ended, round(duration_s / 60) AS minutes, status
  FROM export.batch
 WHERE started >= now() - interval '7 days'
 ORDER BY started DESC;
```

**Gemiddelde temperatuur tijdens elke batch**

```sql
SELECT b.batch_id, b.product, b.started,
       sum(a.value * a.good_s) / nullif(sum(a.good_s), 0) AS average,
       min(a.min) AS lowest, max(a.max) AS highest
  FROM export.batch b
 CROSS JOIN LATERAL export.average(b.unit || '.Temp', b.started, coalesce(b.ended, now()), '1 hour') a
 WHERE b.unit = 'TA100100' AND b.started >= now() - interval '7 days'
 GROUP BY b.batch_key, b.batch_id, b.product, b.started
 ORDER BY b.started;
```

**Hoelang duurt elke stap gemiddeld?**

```sql
SELECT step_no, count(*) AS times, round(avg(duration_s) / 60) AS minutes
  FROM export.batch_step
 WHERE unit = 'TA100100' AND level = 'step' AND started >= now() - interval '30 days'
 GROUP BY step_no
 ORDER BY step_no;
```

**Stilstand per reden**

```sql
SELECT reason_group, reason, count(*) AS times, round((sum(duration_s) / 3600)::numeric, 1) AS hours
  FROM export.event
 WHERE began >= now() - interval '30 days'
 GROUP BY reason_group, reason
 ORDER BY hours DESC;
```

## Snel blijven

- Geef altijd een periode, zeker bij `export.measurement`. Filter daar op `ts`.
- Noem de tags die je nodig hebt, en liever een stap van een uur dan alle losse waarden.
- Een query stopt na 10 minuten. Haal een lange periode in stukken op, zoals per maand.
- Tegelijk zijn er 5 verbindingen per account. Sluit een programma dat je niet meer gebruikt.

Elk uur kopiëren naar jullie eigen datawarehouse? Een voorbeeld staat in
[Data for other software](../../data-for-others.md#copying-to-your-own-data-warehouse) (Engels), met de
[foutmeldingen](../../data-for-others.md#when-something-does-not-work) en wat ze betekenen.

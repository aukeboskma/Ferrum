### Toegevoegd
- De runtime maakt batch-events uit de batchkoppeling van units: batch- en stapstart/-einde,
  hold en restart komen in `batch_event` (historian-database, bron `plc-tag`). Open
  batches worden na herstart of failover hervat (`skipper_events::store::open_batches`,
  `UnitTracker::resume`), slechte kwaliteit wordt genegeerd.

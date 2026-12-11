# Roadmap: UltraGraphDB

| Stage                                                                                  | Status        | Specs                                                                                                                                        |
|----------------------------------------------------------------------------------------|---------------|----------------------------------------------------------------------------------------------------------------------------------------------|
| 1. Foundations, shared types and fault simulator                                                         | ✅             | `openspec/changes/archive/2026-10-23-port-stage-1-foundations`                                                                               |
| 2. Storage core                                                                        | ✅             | `openspec/changes/archive/2026-10-25-port-stage-2-storage`                                                                                   |
| 3. Website and public repository                                                       | ✅             |                                                                                                                                              |
| 4. Data model and quad storage                                                         | ✅             | `openspec/changes/archive/2026-10-26-stage-4-data-model-and-quad-storage`                                                                    |
| 5. Transactions, WAL and the zero-copy binary protocol                                 | ✅             | `openspec/changes/archive/2026-11-01-stage-5-transactions-and-binary-protocol`<br>`openspec/changes/archive/2026-11-02-transport-tls`        |
| 5.5. Refactor to prepare for the three-role cluster (frontend, compute, storage)       | ✅             | `openspec/changes/archive/2026-11-09-stage-5-5-three-role-refactor`<br>`openspec/changes/archive/2026-11-09-batch-commits-through-the-roles` |
| 5.7 Benchmark three-role cluster architecture                                          | ✅             | `openspec/changes/archive/2026-11-17-stage-5-8-system-group`                                                                                                                                              |
| 5.8 Merge system and storage group into storage service                                | ✅            | `openspec/changes/archive/2026-11-17-stage-5-8-system-group`                                                                                                    |
| 5.9 Merge frontend and compute node into one service, named compute                    | `progressing`        | `openspec/changes/stage-5-9-compute-role`                                                                                                    |
| 6.3 Storage I/O in longshore: the tile store's file path on io_uring, decided by E9     | `open`        | `openspec/designs/UltraGraphDB Storage IO in Longshore.md`                                                                                   |
| 6.4 The pooled WAL behind `OrderedLog`, on longshore's I/O in place of compio            | `open`        | groundwork: `openspec/changes/adopt-longshore-wal`                                                                                           |
| 6.5 The tile store: a graph-native storage engine replacing the KV store               | `open`        | `openspec/changes/stage-6-5-tile-store`                                                                                                      |
| 6.6 UGS: the full data schema, DDL, and its implementation                             | `paused`      | `openspec/changes/stage-6-6-ugs-data-definition`                                                                                             |
| 6.7 Harden transactions with chaos testing against multiple UGS schemata               | `open`        |                                                                                                                                              |
| 7. Query core with RBAC: SPARQL and GQL where they overlap; Add RBAC early             | `open`        |                                                                                                                                              |
| 7.5. Fuzzy test and harden query core                                                  | `open`        |                                                                                                                                              |
| 8.Clustering with VSR replication in a single container for the DeepBrain MVP   | `open`        | `openspec/changes/stage-8-vsr` (the crate); the database's groups on it in a later stage-8 change                                           |
| 9. Full SPARQL and GQL conformance                                                     | `open`        |                                                                                                                                              |
| 10. Full distributed clustering: sharding and replication at scale!                    | `open`        |                                                                                                                                              |
| 11. API node: generated Protobuf, JSON Schema and GraphQL served by a stateless binary | `open`        |                                                                                                                                              |
| 12. Schema evolution with checked data migration                                      | `open`        |                                                                                                                                              |
| 13. Bolt  Protocol adapter for NEO4J support| `open`        |                                                                                                                                              |
| 14. Graph algorithms & analytics| `open`        |                                                                                                                                              |


The stages run in the order of the table. UGS was stage 6 until 2026-11-12 and is now stage 6.6. Stage 6.4 was added on
2026-12-11: the write-ahead log that arrived from longshore becomes the database's log, on longshore's I/O, before the
tile store and stage 8's replication build on it.

The architecture these stages build is
`openspec/designs/UltraGraphDB Distribution Architecture.md`.

Next

- verify and implement stage 5.9
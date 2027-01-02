# Changelog

## [0.47.10](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.9...v0.47.10) (2027-01-02)


### Bug Fixes

* **deps:** build on SQLBabel v0.179.0 ([#284](https://github.com/sqlstack-io/sqlmetric/issues/284)) ([7b9adc2](https://github.com/sqlstack-io/sqlmetric/commit/7b9adc2217fa4fb8f8003bab7e0a91dda835cded))

## [0.47.9](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.8...v0.47.9) (2027-01-01)


### Bug Fixes

* **deps:** build on SQLBabel v0.178.0 ([#282](https://github.com/sqlstack-io/sqlmetric/issues/282)) ([bf055f5](https://github.com/sqlstack-io/sqlmetric/commit/bf055f5cb3736de62fcf6112d6819963f882cd46))

## [0.47.8](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.7...v0.47.8) (2027-01-01)


### Bug Fixes

* **deps:** build on SQLBabel v0.177.0 ([#280](https://github.com/sqlstack-io/sqlmetric/issues/280)) ([dd3a4f7](https://github.com/sqlstack-io/sqlmetric/commit/dd3a4f7ed1bb1d35d348ffc233da661371c75b58))

## [0.47.7](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.6...v0.47.7) (2027-01-01)


### Bug Fixes

* **deps:** build on SQLBabel v0.176.0 ([#278](https://github.com/sqlstack-io/sqlmetric/issues/278)) ([709f1a3](https://github.com/sqlstack-io/sqlmetric/commit/709f1a316694e5777f9810ca1330e7074e7cb79b))

## [0.47.6](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.5...v0.47.6) (2026-12-31)


### Bug Fixes

* **deps:** build on SQLBabel v0.175.1 ([#276](https://github.com/sqlstack-io/sqlmetric/issues/276)) ([9ff6643](https://github.com/sqlstack-io/sqlmetric/commit/9ff66431c819c37b9c745891db5f570fe15f8b91))

## [0.47.5](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.4...v0.47.5) (2026-12-31)


### Bug Fixes

* **deps:** build on SQLBabel v0.175.0 ([#274](https://github.com/sqlstack-io/sqlmetric/issues/274)) ([21a5f5c](https://github.com/sqlstack-io/sqlmetric/commit/21a5f5c5be8c0f63ba0f2aa3c31109ad6e08fb6a))

## [0.47.4](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.3...v0.47.4) (2026-12-31)


### Bug Fixes

* **deps:** build on SQLBabel v0.174.0 ([#272](https://github.com/sqlstack-io/sqlmetric/issues/272)) ([9b6e07f](https://github.com/sqlstack-io/sqlmetric/commit/9b6e07fd40ddfacab508ef58a6fd579b94017d9f))

## [0.47.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.2...v0.47.3) (2026-12-31)


### Bug Fixes

* **deps:** build on SQLBabel v0.173.0 ([#270](https://github.com/sqlstack-io/sqlmetric/issues/270)) ([b7e78b6](https://github.com/sqlstack-io/sqlmetric/commit/b7e78b6e1e0ab8ca302462f80e266ca0a6a7918e))

## [0.47.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.1...v0.47.2) (2026-12-30)


### Bug Fixes

* **deps:** build on SQLBabel v0.172.0 ([#268](https://github.com/sqlstack-io/sqlmetric/issues/268)) ([cfeafa9](https://github.com/sqlstack-io/sqlmetric/commit/cfeafa9092db0a8041457db46016554077c08458))

## [0.47.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.47.0...v0.47.1) (2026-12-29)


### Bug Fixes

* **deps:** build on SQLBabel v0.171.1 ([#265](https://github.com/sqlstack-io/sqlmetric/issues/265)) ([f01f9ad](https://github.com/sqlstack-io/sqlmetric/commit/f01f9ad140bcc15429cbd16aeb6287806d60ee02))

## [0.47.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.46.1...v0.47.0) (2026-12-29)


### Features

* order and limit in queries, semantic SQL and saved queries ([#257](https://github.com/sqlstack-io/sqlmetric/issues/257)) ([c337d1d](https://github.com/sqlstack-io/sqlmetric/commit/c337d1d133ee2727a08eca46554c4b47ada80a9f))


### Behaviour changes

* Order and limit work on DuckDB only in this release. On Snowflake, BigQuery and Databricks, `compile` now refuses with SM013 a saved query that sets `order_by` or `limit`, and a query given `--order`, `--limit`, or ORDER BY or LIMIT in `--sql`. Before, 0.46.1 compiled such a saved query and dropped its order and limit with an SM012 warning. ClickHouse refuses every query for now.

## [0.46.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.46.0...v0.46.1) (2026-12-29)


### Bug Fixes

* **metricflow:** leave out a saved query grouped by a date part ([#259](https://github.com/sqlstack-io/sqlmetric/issues/259)) ([e0fb880](https://github.com/sqlstack-io/sqlmetric/commit/e0fb880b84e5692f8d9e9bfcc880110e8b5fa533))

## [0.46.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.45.1...v0.46.0) (2026-12-29)


### Features

* answer MCP by default on dev and serve, with query_metrics in semantic SQL ([#256](https://github.com/sqlstack-io/sqlmetric/issues/256)) ([9ee981c](https://github.com/sqlstack-io/sqlmetric/commit/9ee981c3abe88c753dc933c57dc5a674797fc007))

### Behaviour changes

* `sqlmetric serve` and `sqlmetric dev` no longer open a PostgreSQL port by default; they answer MCP clients.
* `query_metrics` takes the semantic SQL that `sqlmetric query --sql` takes. Before: `SELECT "orders.channel", SUM("orders.revenue") FROM sales GROUP BY 1`. After: `SELECT orders.channel, orders.revenue FROM sales GROUP BY 1`.

## [0.45.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.45.0...v0.45.1) (2026-12-29)


### Bug Fixes

* **metricflow:** leave out a metric of a custom grain or unknown type ([#253](https://github.com/sqlstack-io/sqlmetric/issues/253)) ([05e5291](https://github.com/sqlstack-io/sqlmetric/commit/05e5291e5c8e8a8ae8ab0b39ed966a510e60a760))

## [0.45.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.44.0...v0.45.0) (2026-12-29)


### ⚠ BREAKING CHANGES

* Rust struct literals and exhaustive matches need one line each for SemanticProject.physical_relations, PlannedQuery.physical_relations, SemanticModel.columns_partial and TimeSpine.data_type. Use Default::default() for the maps, false for complete columns and None for an untyped spine; bind each new field or use .. in matches.

### Features

* resolve warehouse column types and preserve explicit table names ([#250](https://github.com/sqlstack-io/sqlmetric/issues/250)) ([ea9d520](https://github.com/sqlstack-io/sqlmetric/commit/ea9d5204e74e8825168764d3f0928d8574a848bf))

## [0.44.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.43.2...v0.44.0) (2026-12-29)


### Features

* compile metric queries for Snowflake ([#244](https://github.com/sqlstack-io/sqlmetric/issues/244)) ([f2c17f7](https://github.com/sqlstack-io/sqlmetric/commit/f2c17f70253af89ef4c5d23fd0d02db179ed24e6))

## [0.43.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.43.1...v0.43.2) (2026-12-28)


### Bug Fixes

* **deps:** build on SQLBabel v0.170.0 ([#241](https://github.com/sqlstack-io/sqlmetric/issues/241)) ([223c7e4](https://github.com/sqlstack-io/sqlmetric/commit/223c7e4a48585ef92e1bbfa565123c75331dbaa7))

## [0.43.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.43.0...v0.43.1) (2026-12-28)


### Bug Fixes

* **dev:** describe a DECLAREd cursor's portal with its columns ([#239](https://github.com/sqlstack-io/sqlmetric/issues/239)) ([5b875ff](https://github.com/sqlstack-io/sqlmetric/commit/5b875ff0c5751a6834170fbf86a2a2fa3d81c3e0))

## [0.43.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.42.0...v0.43.0) (2026-12-28)


### Features

* **metrics:** answer metric_time without a grain at the metrics' default grain ([#237](https://github.com/sqlstack-io/sqlmetric/issues/237)) ([56eb2ad](https://github.com/sqlstack-io/sqlmetric/commit/56eb2adcc9d1f854a49a805fb60c391515854eef))

## [0.42.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.41.0...v0.42.0) (2026-12-28)


### Features

* **dev:** stream a semantic view's rows from DuckDB, past 100,000 raw rows ([#234](https://github.com/sqlstack-io/sqlmetric/issues/234)) ([b011ecf](https://github.com/sqlstack-io/sqlmetric/commit/b011ecf7ff59e6e41bd56427540c6e0efcbd546e))


### Bug Fixes

* **dev:** push WHERE terms into an outer join's preserved inner and nested joins ([#236](https://github.com/sqlstack-io/sqlmetric/issues/236)) ([e0174ef](https://github.com/sqlstack-io/sqlmetric/commit/e0174ef169a82bd12d68ebe64b6d44246d7e6f62))

## [0.41.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.40.6...v0.41.0) (2026-12-28)


### Features

* **dev:** send a statement's rows as the engine computes them ([#232](https://github.com/sqlstack-io/sqlmetric/issues/232)) ([48a0548](https://github.com/sqlstack-io/sqlmetric/commit/48a05482efadcd615eff422aa231754631c45c75))

## [0.40.6](https://github.com/sqlstack-io/sqlmetric/compare/v0.40.5...v0.40.6) (2026-12-28)


### Bug Fixes

* **dev:** stop computing a statement once it is cancelled ([#230](https://github.com/sqlstack-io/sqlmetric/issues/230)) ([5aa9f0f](https://github.com/sqlstack-io/sqlmetric/commit/5aa9f0fc36f8d4c684e3f1f724d187ff17ce7cda))

## [0.40.5](https://github.com/sqlstack-io/sqlmetric/compare/v0.40.4...v0.40.5) (2026-12-28)


### Bug Fixes

* **dev:** keep an EXISTS or IN over a one-row VALUES column a semi-join ([#228](https://github.com/sqlstack-io/sqlmetric/issues/228)) ([9e9b9f3](https://github.com/sqlstack-io/sqlmetric/commit/9e9b9f3ab2dddda77b7cff2c06e0a98ebaee8d2a))

## [0.40.4](https://github.com/sqlstack-io/sqlmetric/compare/v0.40.3...v0.40.4) (2026-12-28)


### Bug Fixes

* **dev:** filter an outer join's preserved side by its WHERE terms before the join ([#225](https://github.com/sqlstack-io/sqlmetric/issues/225)) ([1b61b6a](https://github.com/sqlstack-io/sqlmetric/commit/1b61b6a94effa329e12f5f6a12f9826159d60039))

## [0.40.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.40.2...v0.40.3) (2026-12-28)


### Bug Fixes

* **dev:** apply a relation's own conditions before a pulled-up semi-join ([#224](https://github.com/sqlstack-io/sqlmetric/issues/224)) ([2a11e5e](https://github.com/sqlstack-io/sqlmetric/commit/2a11e5ef8c7ad9c9a8930cd13e53158080ac5323))

## [0.40.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.40.1...v0.40.2) (2026-12-28)


### Bug Fixes

* **dev:** order a folded condition's terms by cost, as PostgreSQL does ([#221](https://github.com/sqlstack-io/sqlmetric/issues/221)) ([31c1fc3](https://github.com/sqlstack-io/sqlmetric/commit/31c1fc315230b539a26ae5adb424971df8247b25))

## [0.40.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.40.0...v0.40.1) (2026-12-28)


### Bug Fixes

* **dev:** answer failing joins beside semi-joins through their equalities ([#219](https://github.com/sqlstack-io/sqlmetric/issues/219)) ([0177c48](https://github.com/sqlstack-io/sqlmetric/commit/0177c48448de4d3b6e2ed91dfe91befaef00fd23))

## [0.40.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.39.0...v0.40.0) (2026-12-28)


### Features

* **dev:** read metric ranges and filter rows by metric on single-grain views ([#217](https://github.com/sqlstack-io/sqlmetric/issues/217)) ([bf27999](https://github.com/sqlstack-io/sqlmetric/commit/bf27999177ee6d0e44a5f66c804a34c6ac89fcd8))

## [0.39.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.38.5...v0.39.0) (2026-12-28)


### Features

* **dev:** read the rows of single-grain semantic views ([#215](https://github.com/sqlstack-io/sqlmetric/issues/215)) ([ad745fb](https://github.com/sqlstack-io/sqlmetric/commit/ad745fb6b51d4d096d7eb84673f4984c6ae40f81))

## [0.38.5](https://github.com/sqlstack-io/sqlmetric/compare/v0.38.4...v0.38.5) (2026-12-28)


### Bug Fixes

* **dev:** read MIN and MAX only of min and max metrics ([#213](https://github.com/sqlstack-io/sqlmetric/issues/213)) ([2ee8107](https://github.com/sqlstack-io/sqlmetric/commit/2ee8107e791198b467522bff2ce0a334a8e09041))

## [0.38.4](https://github.com/sqlstack-io/sqlmetric/compare/v0.38.3...v0.38.4) (2026-12-28)


### Bug Fixes

* **dev:** answer Tableau's table read and count of records over views ([#211](https://github.com/sqlstack-io/sqlmetric/issues/211)) ([bab49c9](https://github.com/sqlstack-io/sqlmetric/commit/bab49c9bce8fbcf7d4d8bdf495bb2dc84e869e79))

## [0.38.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.38.2...v0.38.3) (2026-12-28)


### Bug Fixes

* **dev:** count a view's rows for COUNT(*), without its count metric's own filter ([#208](https://github.com/sqlstack-io/sqlmetric/issues/208)) ([fcb6499](https://github.com/sqlstack-io/sqlmetric/commit/fcb649905e5670756979eab1cad943e3c4ad1608))
* **dev:** plan listings without the row count COUNT(*) reads ([#210](https://github.com/sqlstack-io/sqlmetric/issues/210)) ([7a27b3a](https://github.com/sqlstack-io/sqlmetric/commit/7a27b3a059e1ad48cd3b32f5b0a5043582f6d30a))

## [0.38.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.38.1...v0.38.2) (2026-12-28)


### Bug Fixes

* **dev:** answer joins whose equivalence class holds two constants ([#204](https://github.com/sqlstack-io/sqlmetric/issues/204)) ([9954975](https://github.com/sqlstack-io/sqlmetric/commit/9954975b1a823c7afc61693cff6404d097c6cd45))
* **dev:** merge integer equalities of two types into one class ([#206](https://github.com/sqlstack-io/sqlmetric/issues/206)) ([ac70217](https://github.com/sqlstack-io/sqlmetric/commit/ac70217910d80d9e624179fd3b24c04f5fb892e8))

## [0.38.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.38.0...v0.38.1) (2026-12-28)


### Bug Fixes

* **dev:** match PostgreSQL on domain value modifiers, comparisons and grouping ([#202](https://github.com/sqlstack-io/sqlmetric/issues/202)) ([10bf4e2](https://github.com/sqlstack-io/sqlmetric/commit/10bf4e208309fee917ec2e946775acca5d0daba7))

## [0.38.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.37.4...v0.38.0) (2026-12-28)


### Features

* **dev:** type information_schema domain values as PostgreSQL does ([#200](https://github.com/sqlstack-io/sqlmetric/issues/200)) ([1a3e12c](https://github.com/sqlstack-io/sqlmetric/commit/1a3e12c662f0bb507ad88a867a3bc10f1ca2020e))

## [0.37.4](https://github.com/sqlstack-io/sqlmetric/compare/v0.37.3...v0.37.4) (2026-12-27)


### Bug Fixes

* **dev:** read TimeZone startup keys in any case and refuse DISCARD ALL mid-pipeline ([#198](https://github.com/sqlstack-io/sqlmetric/issues/198)) ([928c20f](https://github.com/sqlstack-io/sqlmetric/commit/928c20f3d8b83f402143cb4f458996cc3b444788))

## [0.37.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.37.2...v0.37.3) (2026-12-27)


### Bug Fixes

* **views:** answer aggregates over a subquery projecting a view's columns ([bd894b7](https://github.com/sqlstack-io/sqlmetric/commit/bd894b7a14a098f95d8ca2b54892caeb1ae8874e))

## [0.37.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.37.1...v0.37.2) (2026-12-27)


### Bug Fixes

* **deps:** build on SQLBabel v0.165.0 ([#194](https://github.com/sqlstack-io/sqlmetric/issues/194)) ([baf0e5b](https://github.com/sqlstack-io/sqlmetric/commit/baf0e5b79ec3bbd9666138e6d51f27c399943cf1))

## [0.37.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.37.0...v0.37.1) (2026-12-27)


### Bug Fixes

* **dev:** answer DISCARD, so Npgsql's pooled connections reset ([#192](https://github.com/sqlstack-io/sqlmetric/issues/192)) ([55c584a](https://github.com/sqlstack-io/sqlmetric/commit/55c584ac20edac138a69e9558a1bb8e0e6c8f389))

## [0.37.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.36.0...v0.37.0) (2026-12-27)


### Features

* **views:** answer COUNT(*) and SELECT DISTINCT on semantic views ([#189](https://github.com/sqlstack-io/sqlmetric/issues/189)) ([fd506e6](https://github.com/sqlstack-io/sqlmetric/commit/fd506e69420b3b0798db72612f6288125b915567))

## [0.36.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.35.0...v0.36.0) (2026-12-27)


### Features

* **views:** list dimension values for a GROUP BY without metrics ([#186](https://github.com/sqlstack-io/sqlmetric/issues/186)) ([60e5af1](https://github.com/sqlstack-io/sqlmetric/commit/60e5af15403ede30ebf8b8b2cfbfd25653f51ad3))

## [0.35.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.34.1...v0.35.0) (2026-12-27)


### Features

* **serve:** follow the semantic layer a SQLBuild server publishes ([#184](https://github.com/sqlstack-io/sqlmetric/issues/184)) ([1a4a591](https://github.com/sqlstack-io/sqlmetric/commit/1a4a59190191e3802171a1dbd1c13f35432fd272))

## [0.34.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.34.0...v0.34.1) (2026-12-27)


### Bug Fixes

* **dev:** answer WITH RECURSIVE, ROW(), grouped subqueries, windows under LIMIT and current_time ([#182](https://github.com/sqlstack-io/sqlmetric/issues/182)) ([2f5a35d](https://github.com/sqlstack-io/sqlmetric/commit/2f5a35dcde39565cb5bf777f58af7b8f66860574))

## [0.34.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.33.2...v0.34.0) (2026-12-27)


### Features

* **serve:** answer MCP clients over HTTP, signing them in by token or OAuth access token ([#180](https://github.com/sqlstack-io/sqlmetric/issues/180)) ([fca87b3](https://github.com/sqlstack-io/sqlmetric/commit/fca87b373100a40ec0c2f3d5c12c91c23c69c4a0))

## [0.33.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.33.1...v0.33.2) (2026-12-27)


### Bug Fixes

* **dev:** answer float casts to text, array slices and int2vector comparisons, and refuse unknown types as PostgreSQL 17 ([#175](https://github.com/sqlstack-io/sqlmetric/issues/175)) ([9cc1307](https://github.com/sqlstack-io/sqlmetric/commit/9cc13072fd5a711fbb6d13e9dcb436b5ca3f1c15))

## [0.33.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.33.0...v0.33.1) (2026-12-27)


### Bug Fixes

* **dev:** read statement_timeout and DateStyle as PostgreSQL 17, and answer SHOW, startup options and DEALLOCATE as it does ([#177](https://github.com/sqlstack-io/sqlmetric/issues/177)) ([a08a015](https://github.com/sqlstack-io/sqlmetric/commit/a08a015262fe10a4fcf1b1c186c288fd5b25d3a6))

## [0.33.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.32.2...v0.33.0) (2026-12-27)


### Features

* **serve:** sign clients in by token, each reading its own caller's views ([#173](https://github.com/sqlstack-io/sqlmetric/issues/173)) ([82339f4](https://github.com/sqlstack-io/sqlmetric/commit/82339f4fbfb418365eb3988a2392b44b64206d88))

## [0.32.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.32.1...v0.32.2) (2026-12-27)


### Bug Fixes

* **dev:** keep session settings with transaction blocks and savepoints ([#172](https://github.com/sqlstack-io/sqlmetric/issues/172)) ([7c8c7c1](https://github.com/sqlstack-io/sqlmetric/commit/7c8c7c1cb300b1daceb9014951901966ffc52a13))

## [0.32.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.32.0...v0.32.1) (2026-12-27)


### Bug Fixes

* **dev:** answer pg_*_is_visible from the search path and refuse joins through expression keys ([#170](https://github.com/sqlstack-io/sqlmetric/issues/170)) ([ba3ff65](https://github.com/sqlstack-io/sqlmetric/commit/ba3ff654210f232d31666b006c7d95b30bc4dfec))

## [0.32.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.31.0...v0.32.0) (2026-12-27)


### Features

* **dev:** a login whose name matches an existing schema now resolves unqualified names there first, as PostgreSQL does ([3025b84](https://github.com/sqlstack-io/sqlmetric/commit/3025b84ebd58151a139a9c3eb3c32ff8d886ad25))
* **dev:** answer the remaining BI catalog queries and PostgreSQL's derived join keys ([#168](https://github.com/sqlstack-io/sqlmetric/issues/168)) ([3025b84](https://github.com/sqlstack-io/sqlmetric/commit/3025b84ebd58151a139a9c3eb3c32ff8d886ad25))

## [0.31.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.30.5...v0.31.0) (2026-12-27)


### Features

* **dev:** answer every statement with the engine and delete the DataFusion fallback ([#156](https://github.com/sqlstack-io/sqlmetric/issues/156)) ([4fe56e2](https://github.com/sqlstack-io/sqlmetric/commit/4fe56e2352f9c4d8b894fa569bbb1b479af4e6f9))

## [0.30.5](https://github.com/sqlstack-io/sqlmetric/compare/v0.30.4...v0.30.5) (2026-12-26)


### Bug Fixes

* **deps:** build on SQLBabel v0.161.0 ([#164](https://github.com/sqlstack-io/sqlmetric/issues/164)) ([c2e1555](https://github.com/sqlstack-io/sqlmetric/commit/c2e1555d1f19be5e0c4242772be682ca2af021af))
* **dev:** refuse json_build_object's answer where PostgreSQL reads it as json ([#163](https://github.com/sqlstack-io/sqlmetric/issues/163)) ([63d40c5](https://github.com/sqlstack-io/sqlmetric/commit/63d40c5b1ed415727cad02c5537fd1cbb51d3024))

## [0.30.4](https://github.com/sqlstack-io/sqlmetric/compare/v0.30.3...v0.30.4) (2026-12-26)


### Bug Fixes

* **dev:** refuse pg_typeof and arrays over information_schema's domains ([#161](https://github.com/sqlstack-io/sqlmetric/issues/161)) ([f4d40e6](https://github.com/sqlstack-io/sqlmetric/commit/f4d40e6cfff4551e30caba559d235edecaaf6998))

## [0.30.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.30.2...v0.30.3) (2026-12-26)


### Bug Fixes

* **dev:** refuse pg_get_expr over expression trees and order reg types by oid ([#159](https://github.com/sqlstack-io/sqlmetric/issues/159)) ([606d0c0](https://github.com/sqlstack-io/sqlmetric/commit/606d0c0988956bd4a5321f03bbbda3f7f4b747de))

## [0.30.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.30.1...v0.30.2) (2026-12-26)


### Bug Fixes

* **dev:** compare IN items and round cursor float arrays as PostgreSQL 17 does ([#157](https://github.com/sqlstack-io/sqlmetric/issues/157)) ([76876a3](https://github.com/sqlstack-io/sqlmetric/commit/76876a30adbdc47a0448ece9a0dd99dba59cae1d))

## [0.30.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.30.0...v0.30.1) (2026-12-26)


### Bug Fixes

* **deps:** build on SQLBabel v0.160.0 ([#154](https://github.com/sqlstack-io/sqlmetric/issues/154)) ([cedfda6](https://github.com/sqlstack-io/sqlmetric/commit/cedfda631600fc468085cd95b89c16f98cff5832))

## [0.30.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.10...v0.30.0) (2026-12-26)


### Features

* **engine:** answer arrays, reg types, regex and the last catalog queries on the engine ([#147](https://github.com/sqlstack-io/sqlmetric/issues/147)) ([c613aae](https://github.com/sqlstack-io/sqlmetric/commit/c613aaeebd09729f46265c7922396dcaf7e3d104))

## [0.29.10](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.9...v0.29.10) (2026-12-26)


### Bug Fixes

* **deps:** build on SQLBabel v0.159.0 ([#150](https://github.com/sqlstack-io/sqlmetric/issues/150)) ([4c6dfa2](https://github.com/sqlstack-io/sqlmetric/commit/4c6dfa26d0b4b15b402a4106e23eb8606ca120a9))

## [0.29.9](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.8...v0.29.9) (2026-12-26)


### Bug Fixes

* **dev:** refuse regproc values the fallback would answer as an oid ([#148](https://github.com/sqlstack-io/sqlmetric/issues/148)) ([0e99349](https://github.com/sqlstack-io/sqlmetric/commit/0e99349621e17e0476f56aaa80a9cd6895819f51))

## [0.29.8](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.7...v0.29.8) (2026-12-26)


### Bug Fixes

* **dev:** type nullif, order float sums and add them in sequence on the fallback ([#145](https://github.com/sqlstack-io/sqlmetric/issues/145)) ([0bec0cd](https://github.com/sqlstack-io/sqlmetric/commit/0bec0cdbe89510c000027abd1a6c6557ea0e4f66))

## [0.29.7](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.6...v0.29.7) (2026-12-26)


### Bug Fixes

* **dev:** compute float sum and avg as PostgreSQL does on the fallback ([#142](https://github.com/sqlstack-io/sqlmetric/issues/142)) ([7b3a091](https://github.com/sqlstack-io/sqlmetric/commit/7b3a09107b8df5ccf9f5361f416037be5a428031))

## [0.29.6](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.5...v0.29.6) (2026-12-26)


### Bug Fixes

* **dev:** compute and write floats as PostgreSQL does on the fallback ([#141](https://github.com/sqlstack-io/sqlmetric/issues/141)) ([1f6a768](https://github.com/sqlstack-io/sqlmetric/commit/1f6a768d59070b66ebb44c2726721fb7de66f1e8))

## [0.29.5](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.4...v0.29.5) (2026-12-26)


### Bug Fixes

* **dev:** round numeric-and-float arithmetic once and keep negative zero ([#139](https://github.com/sqlstack-io/sqlmetric/issues/139)) ([1888108](https://github.com/sqlstack-io/sqlmetric/commit/1888108e5390147746db11834fac6b1ce1f18572))

## [0.29.4](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.3...v0.29.4) (2026-12-26)


### Bug Fixes

* **dev:** cast a numeric to a float through its text ([#137](https://github.com/sqlstack-io/sqlmetric/issues/137)) ([ea382f1](https://github.com/sqlstack-io/sqlmetric/commit/ea382f183e84328dedf161412e03e8f1375b6d12))

## [0.29.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.2...v0.29.3) (2026-12-25)


### Bug Fixes

* **dev:** compare a numeric with a float as double precision ([#135](https://github.com/sqlstack-io/sqlmetric/issues/135)) ([a50ab8d](https://github.com/sqlstack-io/sqlmetric/commit/a50ab8df32a7f48bc783a4c9382f442e4f12dffc))
* **dev:** refuse a float read as numeric beside a numeric ([#134](https://github.com/sqlstack-io/sqlmetric/issues/134)) ([77438d9](https://github.com/sqlstack-io/sqlmetric/commit/77438d98394cecd2c3e1c7770b80602a6a9637e3))

## [0.29.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.1...v0.29.2) (2026-12-25)


### Bug Fixes

* **dev:** refuse numeric square roots, exponentials, logarithms and powers ([#132](https://github.com/sqlstack-io/sqlmetric/issues/132)) ([ffa3e40](https://github.com/sqlstack-io/sqlmetric/commit/ffa3e4077b0d73d1dd5a5652bf30a6f8cdbb2a67))

## [0.29.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.29.0...v0.29.1) (2026-12-25)


### Bug Fixes

* **deps:** build on SQLBabel v0.154.0 ([#130](https://github.com/sqlstack-io/sqlmetric/issues/130)) ([4f09747](https://github.com/sqlstack-io/sqlmetric/commit/4f09747c72fcfd0c92d55f625dff2ef4ff9528b9))

## [0.29.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.28.3...v0.29.0) (2026-12-25)


### Features

* **dev:** read session statements, prepared statements and cursors with SQLBabel before the fallback ([#128](https://github.com/sqlstack-io/sqlmetric/issues/128)) ([73b0976](https://github.com/sqlstack-io/sqlmetric/commit/73b0976f499c72b011d46c687e1a4ee798fde150))

## [0.28.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.28.2...v0.28.3) (2026-12-25)


### Bug Fixes

* **dev:** refuse FETCH 0, which read every row left instead of the current one ([#126](https://github.com/sqlstack-io/sqlmetric/issues/126)) ([b387ec6](https://github.com/sqlstack-io/sqlmetric/commit/b387ec6244a4f73f5255614247cd81a4a0784196))

## [0.28.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.28.1...v0.28.2) (2026-12-25)


### Bug Fixes

* **dev:** quote each search_path name as PostgreSQL shows it ([#124](https://github.com/sqlstack-io/sqlmetric/issues/124)) ([ed82a6f](https://github.com/sqlstack-io/sqlmetric/commit/ed82a6f35de63fdc6e00d58c4aa051d615c13ea9))

## [0.28.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.28.0...v0.28.1) (2026-12-25)


### Bug Fixes

* **dev:** write the largest double rounded below its shortest form as a number, not Infinity ([#121](https://github.com/sqlstack-io/sqlmetric/issues/121)) ([a7e58b6](https://github.com/sqlstack-io/sqlmetric/commit/a7e58b606ed5efc0ede7c9cc6a2ec40b455ce5e7))

## [0.28.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.8...v0.28.0) (2026-12-25)


### Features

* **dev:** answer catalog listings, catalog types and functions, information_schema and character types in the engine ([#120](https://github.com/sqlstack-io/sqlmetric/issues/120)) ([643ebc8](https://github.com/sqlstack-io/sqlmetric/commit/643ebc883156c841cd8e20478692e0544d9c040a))

## [0.27.8](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.7...v0.27.8) (2026-12-25)


### Bug Fixes

* **dev:** refuse a character value where its padding counts on the fallback, and describe bounded columns as PostgreSQL 17 does ([#118](https://github.com/sqlstack-io/sqlmetric/issues/118)) ([6a184b7](https://github.com/sqlstack-io/sqlmetric/commit/6a184b7972c4591eb15b2ed2ebcf7f54fc3975cb))

## [0.27.7](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.6...v0.27.7) (2026-12-25)


### Bug Fixes

* **deps:** build on SQLBabel v0.149.1 ([#116](https://github.com/sqlstack-io/sqlmetric/issues/116)) ([0a52df4](https://github.com/sqlstack-io/sqlmetric/commit/0a52df4f83ee4899efcfa8bc32f57ece367602d1))

## [0.27.6](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.5...v0.27.6) (2026-12-25)


### Bug Fixes

* **dev:** keep a bounded character cast's first n characters on the fallback ([#114](https://github.com/sqlstack-io/sqlmetric/issues/114)) ([bdfe31b](https://github.com/sqlstack-io/sqlmetric/commit/bdfe31b0e58b651be80b527b37cfb9ebc10258de))

## [0.27.5](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.4...v0.27.5) (2026-12-25)


### Bug Fixes

* **dev:** compare a real meeting an integer subquery column in IN as double precision ([#112](https://github.com/sqlstack-io/sqlmetric/issues/112)) ([f452968](https://github.com/sqlstack-io/sqlmetric/commit/f45296887b82128871254017fdbd8cb5d97b4fa7))

## [0.27.4](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.3...v0.27.4) (2026-12-25)


### Bug Fixes

* **dev:** read a real meeting an integer or numeric as double precision on the fallback ([#110](https://github.com/sqlstack-io/sqlmetric/issues/110)) ([d7dc6dc](https://github.com/sqlstack-io/sqlmetric/commit/d7dc6dc32a52c4a01a117eb6b5a0fc3de02d5fc5))

## [0.27.3](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.2...v0.27.3) (2026-12-24)


### Bug Fixes

* **dev:** round fallback floats once, from their exact value ([#108](https://github.com/sqlstack-io/sqlmetric/issues/108)) ([d963040](https://github.com/sqlstack-io/sqlmetric/commit/d963040e291e4840793d7a5a4e7b0346f2da310a))

## [0.27.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.1...v0.27.2) (2026-12-24)


### Bug Fixes

* **dev:** sort an aggregation's input as PostgreSQL 17 presorts it ([#106](https://github.com/sqlstack-io/sqlmetric/issues/106)) ([4903aa4](https://github.com/sqlstack-io/sqlmetric/commit/4903aa461869adeedde42fc34a91d94b9bf396a3))

## [0.27.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.27.0...v0.27.1) (2026-12-24)


### Bug Fixes

* **dev:** qualify types outside the search path in format_type ([#103](https://github.com/sqlstack-io/sqlmetric/issues/103)) ([d74ecd3](https://github.com/sqlstack-io/sqlmetric/commit/d74ecd3c74880bf73d5e0e9dfa5d8b223cf3ddd4))

## [0.27.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.26.0...v0.27.0) (2026-12-24)


### Features

* **dev:** answer correlated subqueries and plan-dependent errors in the engine ([#101](https://github.com/sqlstack-io/sqlmetric/issues/101)) ([4d1a4d8](https://github.com/sqlstack-io/sqlmetric/commit/4d1a4d81ae1cfeef72349a03a9b4b7532c028b19))

## [0.26.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.25.2...v0.26.0) (2026-12-24)


### Features

* **dev:** answer set-returning functions, view aggregates and RANGE offsets in the engine ([#99](https://github.com/sqlstack-io/sqlmetric/issues/99)) ([f51786e](https://github.com/sqlstack-io/sqlmetric/commit/f51786e36e624048ccf67278ef78946db0bc1e62))


### Bug Fixes

* **dev:** a NaN frame offset is refused with 22013 instead of answering NULL, and GROUP BY x + 'NaN' is answered instead of refused ([f51786e](https://github.com/sqlstack-io/sqlmetric/commit/f51786e36e624048ccf67278ef78946db0bc1e62))
* **dev:** unaliased aggregates over a semantic view are now labelled sum and max as PostgreSQL labels them, so a BI tool's saved questions see new column names ([f51786e](https://github.com/sqlstack-io/sqlmetric/commit/f51786e36e624048ccf67278ef78946db0bc1e62))

## [0.25.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.25.1...v0.25.2) (2026-12-24)


### Bug Fixes

* **dev:** refuse set-returning functions in CASE and COALESCE as PostgreSQL 17 does ([#97](https://github.com/sqlstack-io/sqlmetric/issues/97)) ([4902cae](https://github.com/sqlstack-io/sqlmetric/commit/4902cae0d1d9e09675348882859ee9dfca39e3c6))

## [0.25.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.25.0...v0.25.1) (2026-12-24)


### Bug Fixes

* **deps:** build on SQLBabel v0.145.0 ([#95](https://github.com/sqlstack-io/sqlmetric/issues/95)) ([7004e8f](https://github.com/sqlstack-io/sqlmetric/commit/7004e8f5d1f4b4afdf752f39148b04b48315f83a))

## [0.25.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.24.0...v0.25.0) (2026-12-24)


### Features

* **dev:** joins, aggregates, subqueries and window functions in the engine ([#92](https://github.com/sqlstack-io/sqlmetric/issues/92)) ([2b3b327](https://github.com/sqlstack-io/sqlmetric/commit/2b3b327d8a2d0793e763425850917cef3f38cc4c))

## [0.24.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.23.0...v0.24.0) (2026-12-24)


### Features

* **engine:** answer filters, sorts, set operations, derived tables and CTEs in dev as PostgreSQL 17 ([#90](https://github.com/sqlstack-io/sqlmetric/issues/90)) ([279404e](https://github.com/sqlstack-io/sqlmetric/commit/279404ef85dbc61057e864a415a3b37999406d14))

## [0.23.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.22.0...v0.23.0) (2026-12-23)


### Features

* **engine:** answer dates, times, text and floats in dev as PostgreSQL 17 ([#88](https://github.com/sqlstack-io/sqlmetric/issues/88)) ([e59e6cb](https://github.com/sqlstack-io/sqlmetric/commit/e59e6cbe735e2f853b480efceeb26f1b29f45f03))

## [0.22.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.21.2...v0.22.0) (2026-12-23)


### Features

* **dev:** answer FROM-less statements with sqlmetric-engine, as PostgreSQL 17 does ([#86](https://github.com/sqlstack-io/sqlmetric/issues/86)) ([896fc87](https://github.com/sqlstack-io/sqlmetric/commit/896fc878e934a5ee956f415046d8f2c7b422bf18))

## [0.21.2](https://github.com/sqlstack-io/sqlmetric/compare/v0.21.1...v0.21.2) (2026-12-23)


### Bug Fixes

* **dev:** answer PostgreSQL 17's values where dev still differs ([#82](https://github.com/sqlstack-io/sqlmetric/issues/82)) ([5c5fda0](https://github.com/sqlstack-io/sqlmetric/commit/5c5fda01f3d7d17fd54191fd920e6a66e932515b))

## [0.21.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.21.0...v0.21.1) (2026-12-23)


### Bug Fixes

* **deps:** build on SQLBabel v0.139.0 ([b72e551](https://github.com/sqlstack-io/sqlmetric/commit/b72e551d79959b8a0067cf9319b4c543daeaf6aa))

## [0.21.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.20.0...v0.21.0) (2026-12-23)


### Features

* **dev:** write each numeric row at PostgreSQL 17's display scale ([#80](https://github.com/sqlstack-io/sqlmetric/issues/80)) ([9719f1f](https://github.com/sqlstack-io/sqlmetric/commit/9719f1fa1cb67273ea9b5fbb1b32f0311be3e8df))

## [0.20.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.19.1...v0.20.0) (2026-12-23)


### Features

* **dev:** answer cubesql catalog reads of Excel, Google Sheets, Metabase and QuickSight ([#78](https://github.com/sqlstack-io/sqlmetric/issues/78)) ([a4b3665](https://github.com/sqlstack-io/sqlmetric/commit/a4b3665d31795dedfea0626d6101848b8ce8643d))

## [0.19.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.19.0...v0.19.1) (2026-12-23)


### Bug Fixes

* **serve:** answer numeric casts, division by zero and failed transactions as PostgreSQL 17 ([#76](https://github.com/sqlstack-io/sqlmetric/issues/76)) ([c644c35](https://github.com/sqlstack-io/sqlmetric/commit/c644c3549e18f21f1237c6219be5eae2d63cac83))

## [0.19.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.18.1...v0.19.0) (2026-12-23)


### Features

* **serve:** answer numeric division, avg and dates as PostgreSQL 17 ([#74](https://github.com/sqlstack-io/sqlmetric/issues/74)) ([9039666](https://github.com/sqlstack-io/sqlmetric/commit/9039666241e93b5916e4a4e285a648354222bb29))

## [0.18.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.18.0...v0.18.1) (2026-12-22)


### Bug Fixes

* **serve:** read the connection's settings as each statement runs ([#72](https://github.com/sqlstack-io/sqlmetric/issues/72)) ([916c90c](https://github.com/sqlstack-io/sqlmetric/commit/916c90cf1c68af686fcd91953c726fce99835953))

## [0.18.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.17.0...v0.18.0) (2026-12-22)


### Features

* **serve:** answer client catalog queries without swaps or NULL subqueries ([#70](https://github.com/sqlstack-io/sqlmetric/issues/70)) ([5c80a11](https://github.com/sqlstack-io/sqlmetric/commit/5c80a1134ccba9b2a248ca898e953d3b9829e2d5))

## [0.17.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.16.0...v0.17.0) (2026-12-22)


### Features

* **serve:** read clients' SQL with dev's own parser ([#68](https://github.com/sqlstack-io/sqlmetric/issues/68)) ([a7d24b2](https://github.com/sqlstack-io/sqlmetric/commit/a7d24b2cc96c572973dcda247f8e65d062a3ae57))

## [0.16.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.15.0...v0.16.0) (2026-12-22)


### Features

* **serve:** answer Postgres clients with dev's own pgwire handlers ([#66](https://github.com/sqlstack-io/sqlmetric/issues/66)) ([fed3021](https://github.com/sqlstack-io/sqlmetric/commit/fed3021303566552204713371666c7a46fbbe86d))

## [0.15.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.14.0...v0.15.0) (2026-12-22)


### Features

* pin SQLBabel v0.131.0 and translate declared relations for other dialects ([#59](https://github.com/sqlstack-io/sqlmetric/issues/59)) ([4e205bf](https://github.com/sqlstack-io/sqlmetric/commit/4e205bf77c95f19ccf233db982349a0919209937))
* **serve:** answer BI tools' time buckets and text casts in a group-by ([#55](https://github.com/sqlstack-io/sqlmetric/issues/55)) ([660c5ca](https://github.com/sqlstack-io/sqlmetric/commit/660c5ca5d204201fdaffe10c527146bd875cb157))
* **serve:** answer pg_catalog from PostgreSQL 17's recorded catalog ([#64](https://github.com/sqlstack-io/sqlmetric/issues/64)) ([01593d6](https://github.com/sqlstack-io/sqlmetric/commit/01593d66b659a2cf318f73463a25c418a20cc09f))


### Bug Fixes

* add age, make_timestamp, sign and pg_encoding_to_char to dev ([#61](https://github.com/sqlstack-io/sqlmetric/issues/61)) ([ba068d5](https://github.com/sqlstack-io/sqlmetric/commit/ba068d50b5514b2fb9460e92310424a029e50248))
* answer correlated scalar subqueries in dev select lists ([#60](https://github.com/sqlstack-io/sqlmetric/issues/60)) ([c421dfe](https://github.com/sqlstack-io/sqlmetric/commit/c421dfe04e19e5bc6a78bbba1d9978c4e26c91d3))
* resolve regclass names by search path and print regtype names in dev ([#62](https://github.com/sqlstack-io/sqlmetric/issues/62)) ([86973ee](https://github.com/sqlstack-io/sqlmetric/commit/86973ee3e036057c595e832da6a0def862066ffe))
* **serve:** report PostgreSQL 17.12 in dev, so psql's \l needs psql 17 or newer ([01593d6](https://github.com/sqlstack-io/sqlmetric/commit/01593d66b659a2cf318f73463a25c418a20cc09f))
* **serve:** round integer casts, write to_char and case text as PostgreSQL does ([#58](https://github.com/sqlstack-io/sqlmetric/issues/58)) ([b4f546d](https://github.com/sqlstack-io/sqlmetric/commit/b4f546d01b188373aeea89562ce6dedcf302a3d3))
* write timestamps, intervals and floats as PostgreSQL does in dev ([#63](https://github.com/sqlstack-io/sqlmetric/issues/63)) ([12e6b84](https://github.com/sqlstack-io/sqlmetric/commit/12e6b84aa6bfe316fdc4ea00164f25394f9fbf7b))

## [0.14.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.13.0...v0.14.0) (2026-12-22)


### Features

* **python:** compile metric queries in-process with the sqlmetric package ([#54](https://github.com/sqlstack-io/sqlmetric/issues/54)) ([1b478eb](https://github.com/sqlstack-io/sqlmetric/commit/1b478eb778eb40a43bc7ea2846f9bea803e16c3a))
* **serve:** read pg_index's vectors from zero as Tableau expects ([#50](https://github.com/sqlstack-io/sqlmetric/issues/50)) ([f9e6a6e](https://github.com/sqlstack-io/sqlmetric/commit/f9e6a6eefd828a03b4962cec794d151a77d630d9))
* **serve:** return set-returning functions' rows in a SELECT list as PostgreSQL does ([#51](https://github.com/sqlstack-io/sqlmetric/issues/51)) ([a9917f9](https://github.com/sqlstack-io/sqlmetric/commit/a9917f902ce99987bcf429b839f99fb832eb5adc))
* **serve:** type pg_constraint's key arrays as PostgreSQL does ([#47](https://github.com/sqlstack-io/sqlmetric/issues/47)) ([117b320](https://github.com/sqlstack-io/sqlmetric/commit/117b3201a698ca46a1867b112e443d96e7c4c242))


### Bug Fixes

* **serve:** cancel a statement that outlasts statement_timeout, rows included ([#52](https://github.com/sqlstack-io/sqlmetric/issues/52)) ([505fc50](https://github.com/sqlstack-io/sqlmetric/commit/505fc50c7d002970d17641ca773972a015538259))

## [0.13.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.12.0...v0.13.0) (2026-12-21)


### Features

* **serve:** answer information_schema's constraint views as PostgreSQL does ([#45](https://github.com/sqlstack-io/sqlmetric/issues/45)) ([58a5e01](https://github.com/sqlstack-io/sqlmetric/commit/58a5e011b0253a3d48432184f16b9c30866a1646))

## [0.12.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.11.1...v0.12.0) (2026-12-21)


### Features

* **serve:** answer current_setting as SHOW does ([#43](https://github.com/sqlstack-io/sqlmetric/issues/43)) ([9c2cb3e](https://github.com/sqlstack-io/sqlmetric/commit/9c2cb3e5cc0b9296f0d3f79019b7967da3d329f1))

## [0.11.1](https://github.com/sqlstack-io/sqlmetric/compare/v0.11.0...v0.11.1) (2026-12-21)


### Bug Fixes

* **serve:** refuse a subquery passed to a function with a clear error ([#40](https://github.com/sqlstack-io/sqlmetric/issues/40)) ([050357e](https://github.com/sqlstack-io/sqlmetric/commit/050357ecb5ca90ea500eb8ec642ab13654e932d0))

## [0.11.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.10.0...v0.11.0) (2026-12-21)


### Features

* **serve:** answer psql's \df as PostgreSQL 17 does ([#38](https://github.com/sqlstack-io/sqlmetric/issues/38)) ([e5d30da](https://github.com/sqlstack-io/sqlmetric/commit/e5d30dadd56e370a841c47aae450c6ee85eeb8ec))

## [0.10.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.9.0...v0.10.0) (2026-12-21)


### Features

* **serve:** connect Power BI's and Excel's Npgsql to dev ([#36](https://github.com/sqlstack-io/sqlmetric/issues/36)) ([22db4de](https://github.com/sqlstack-io/sqlmetric/commit/22db4de669204bde90f664acbc57f1fb2e5c3ff6))

## [0.9.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.8.0...v0.9.0) (2026-12-21)


### Features

* **serve:** answer psql's meta-commands and the settings drivers SHOW over dev ([#34](https://github.com/sqlstack-io/sqlmetric/issues/34)) ([44ff7ab](https://github.com/sqlstack-io/sqlmetric/commit/44ff7ab9578f3bd00d927edbf738ed2a5aed81db))

## [0.8.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.7.0...v0.8.0) (2026-12-21)


### Features

* **serve:** answer Superset's SQLAlchemy and psycopg driver over dev ([#32](https://github.com/sqlstack-io/sqlmetric/issues/32)) ([7726f34](https://github.com/sqlstack-io/sqlmetric/commit/7726f3436db8fe0b88ecb06aa615ad0d14968f57))

## [0.7.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.6.0...v0.7.0) (2026-12-21)


### Features

* log each statement clients send to sqlmetric dev ([#29](https://github.com/sqlstack-io/sqlmetric/issues/29)) ([bcdace8](https://github.com/sqlstack-io/sqlmetric/commit/bcdace8281b55c88abefdb43a66cc7fe47105b59))


### Bug Fixes

* build the Windows wheel without sccache ([#28](https://github.com/sqlstack-io/sqlmetric/issues/28)) ([c9f86d4](https://github.com/sqlstack-io/sqlmetric/commit/c9f86d42d7572361ab234e3e4e932393fe5f66a6))

## [0.6.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.5.0...v0.6.0) (2026-12-21)


### Features

* cache sqlmetric dev answers, keyed on the target's data version ([#25](https://github.com/sqlstack-io/sqlmetric/issues/25)) ([253b01b](https://github.com/sqlstack-io/sqlmetric/commit/253b01b8361fb1a2eeb23e24addc59b14dd5b00e))

## [0.5.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.4.0...v0.5.0) (2026-12-21)


### Features

* allow only listed expressions in query filters and in queries over semantic views ([#23](https://github.com/sqlstack-io/sqlmetric/issues/23)) ([c8481fb](https://github.com/sqlstack-io/sqlmetric/commit/c8481fba3f839fb08f677f4916e8d3abd275d909))

## [0.4.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.3.0...v0.4.0) (2026-12-21)


### Features

* answer aggregates over semantic views in sqlmetric dev ([#21](https://github.com/sqlstack-io/sqlmetric/issues/21)) ([bbe97ff](https://github.com/sqlstack-io/sqlmetric/commit/bbe97ff6f16fd8abe799eab76000993b221368a7))

## [0.3.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.2.0...v0.3.0) (2026-12-20)


### Features

* list semantic views to Postgres clients with sqlmetric dev ([#19](https://github.com/sqlstack-io/sqlmetric/issues/19)) ([d22a990](https://github.com/sqlstack-io/sqlmetric/commit/d22a9907619de135e82c86e23bd9cb2967e60dd9))

## [0.2.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.1.0...v0.2.0) (2026-12-20)


### Features

* render schema, compile and query output from the library ([#16](https://github.com/sqlstack-io/sqlmetric/issues/16)) ([16c0627](https://github.com/sqlstack-io/sqlmetric/commit/16c0627aefd3f01f5aa5a151020419ba7ce25586))

## [0.1.0](https://github.com/sqlstack-io/sqlmetric/compare/v0.0.1...v0.1.0) (2026-12-20)


### Features

* answer start of a period by week, as MetricFlow does ([#14](https://github.com/sqlstack-io/sqlmetric/issues/14)) ([c8500d7](https://github.com/sqlstack-io/sqlmetric/commit/c8500d725cbaf58223e61f2977a901bfa79cf78c))
* apply query where filters to every metric ([#8](https://github.com/sqlstack-io/sqlmetric/issues/8)) ([9f1925a](https://github.com/sqlstack-io/sqlmetric/commit/9f1925ac2f3a928af08792008ca8767e99275128))
* ask semantic views in SQL ([#12](https://github.com/sqlstack-io/sqlmetric/issues/12)) ([0063c8a](https://github.com/sqlstack-io/sqlmetric/commit/0063c8a0ac19ba2e50b57141f2fb8bfb3a75600c))
* compile and query metric queries from the command line ([#9](https://github.com/sqlstack-io/sqlmetric/issues/9)) ([29d3a37](https://github.com/sqlstack-io/sqlmetric/commit/29d3a37f1662cbe1163810a959e2f8bec7a9eb80))
* filter by a metric per entity and by date parts, proven against MetricFlow ([#11](https://github.com/sqlstack-io/sqlmetric/issues/11)) ([2b6ab76](https://github.com/sqlstack-io/sqlmetric/commit/2b6ab766ab1114f97fd12b6e79b7af0eeb51a2df))
* group by composite-key entities, one column per key part ([#8](https://github.com/sqlstack-io/sqlmetric/issues/8)) ([0d6fbf7](https://github.com/sqlstack-io/sqlmetric/commit/0d6fbf701290cc7dd3c8b8041ef2f6713c3d69af))
* join a model to its key's versions at its default time ([#7](https://github.com/sqlstack-io/sqlmetric/issues/7)) ([8fa3d44](https://github.com/sqlstack-io/sqlmetric/commit/8fa3d44dbc0c64601dfe055c827524d289c5f296))
* lower offset_to_grain as a start-of-period time shift ([#10](https://github.com/sqlstack-io/sqlmetric/issues/10)) ([ef38aa6](https://github.com/sqlstack-io/sqlmetric/commit/ef38aa6255638af3b6db91987844b5b43e4d5742))
* plan base metric queries to DuckDB SQL ([#4](https://github.com/sqlstack-io/sqlmetric/issues/4)) ([524ef57](https://github.com/sqlstack-io/sqlmetric/commit/524ef57952357e97ff74a5b8943c91368b1a4870))
* plan conversion metrics, proven against MetricFlow ([#9](https://github.com/sqlstack-io/sqlmetric/issues/9)) ([653403f](https://github.com/sqlstack-io/sqlmetric/commit/653403f23cd402f9dc686c4ccb9d6b99594eaddb))
* plan expression and ratio metrics ([#5](https://github.com/sqlstack-io/sqlmetric/issues/5)) ([bfa4dd5](https://github.com/sqlstack-io/sqlmetric/commit/bfa4dd5b3390a6a2352d978c795f45ff55542b2d))
* plan grain and query-filter stage modifiers ([#4](https://github.com/sqlstack-io/sqlmetric/issues/4)) ([a9ebf9d](https://github.com/sqlstack-io/sqlmetric/commit/a9ebf9dd6a2685807b4d49dd5b5b908e83f05bf7))
* plan time-shifted, cumulative and filled metrics ([#6](https://github.com/sqlstack-io/sqlmetric/issues/6)) ([60eae6a](https://github.com/sqlstack-io/sqlmetric/commit/60eae6a22ab83af74bca8711161d13bc53d85e59))
* **planner:** plan all-time totals, filled cumulative metrics and semi-additive offsets ([#6](https://github.com/sqlstack-io/sqlmetric/issues/6)) ([4f96d6e](https://github.com/sqlstack-io/sqlmetric/commit/4f96d6eb299b7966c030618b0d668161cf773cb1))
* **planner:** plan cumulative windows over non-daily metrics ([#7](https://github.com/sqlstack-io/sqlmetric/issues/7)) ([abb1c1a](https://github.com/sqlstack-io/sqlmetric/commit/abb1c1aaf3b58b1b9373260d51991fcebc321f18))
* **planner:** plan finer offsets and metric-time filters through the spine ([#5](https://github.com/sqlstack-io/sqlmetric/issues/5)) ([5919fad](https://github.com/sqlstack-io/sqlmetric/commit/5919fad6abcd1a917b9b5f385c4297ef7c18729f))
* query semantic views with their default filters ([#10](https://github.com/sqlstack-io/sqlmetric/issues/10)) ([eac7887](https://github.com/sqlstack-io/sqlmetric/commit/eac78877db4359ea239678bdb1e1c31326e4ee84))
* read MetricFlow semantic manifests with --manifest ([#2](https://github.com/sqlstack-io/sqlmetric/issues/2)) ([4c738dd](https://github.com/sqlstack-io/sqlmetric/commit/4c738dda1ea3f81660623060503e99ae70452f81))
* read SQLBuild's compiled semantics from memory ([#13](https://github.com/sqlstack-io/sqlmetric/issues/13)) ([8f73b09](https://github.com/sqlstack-io/sqlmetric/commit/8f73b09dbcaa0fe1d689382d361ec8a947fce494))
* row-level security on semantic views ([#14](https://github.com/sqlstack-io/sqlmetric/issues/14)) ([46c2406](https://github.com/sqlstack-io/sqlmetric/commit/46c24066117bbf6350d635dc81fc3560f046926a))
* seeded shop data and recorded MetricFlow parity answers ([#3](https://github.com/sqlstack-io/sqlmetric/issues/3)) ([e4132fe](https://github.com/sqlstack-io/sqlmetric/commit/e4132fe4703de594005a8f750b56ef55643c02f4))
* workspace, semantic IR, native format, compile and schema ([#1](https://github.com/sqlstack-io/sqlmetric/issues/1)) ([e31668d](https://github.com/sqlstack-io/sqlmetric/commit/e31668d77aa9ca1bcea713a7819637a2e083dc68))
* write compiled queries for BigQuery and Databricks through SQLBabel ([#1](https://github.com/sqlstack-io/sqlmetric/issues/1)) ([7c468a7](https://github.com/sqlstack-io/sqlmetric/commit/7c468a7df2a66d05cf86b70178875460257caa71))
* write query results to Parquet ([#13](https://github.com/sqlstack-io/sqlmetric/issues/13)) ([9e1beb5](https://github.com/sqlstack-io/sqlmetric/commit/9e1beb5625fcb366ac00b083ddf9932310a1d199))


### Bug Fixes

* keep a decimal's scale in medians and interpolated percentiles ([#15](https://github.com/sqlstack-io/sqlmetric/issues/15)) ([d933ebe](https://github.com/sqlstack-io/sqlmetric/commit/d933ebef3384a276f081f456a0059be08f6250b8))

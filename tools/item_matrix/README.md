# Item source matrix gate

`matrix.json` contains the 72 playable item names and keeps each mode's table status separate: `table_direct`, `table_closure`, or `not_in_table`. A direct table entry or table closure is a source-table fact, not proof that a player naturally received the item. Forced test events are labeled `injected_test_only`; natural pickup, controlled box pickup, synthetic evidence, and original-machine runtime remain separate fields.

The 11 texture-only names are negative fixtures. The gate checks the complete `Item::parse` match structure and registry set, checks that none of these names is playable, and verifies each `slot_icon` arm against its expected icon ID. It also checks the `slot_icon` unknown-name fallback remains exactly `-1`; `unknownRocket` is outside the 11. Required test lists are imported from the active `check-item-mode.py` module so derived runtime lists are validated, including the actual cross-pack requirement list.

Run the metadata/oracle gate with:

```sh
python3 tools/item_matrix/matrix.py --verify-oracle
python3 tools/item_matrix/matrix.py --mode single
python3 tools/item_matrix/matrix.py --mode cross
python3 tools/item_matrix/matrix.py --mode full
```

Single-pack mode requires 12 tests. Cross-pack mode adds 12, and full mode adds 8 more (2 renderer and 6 direct room tests) for a total of 32. `check-item-mode.py` performs these required-test assertions while running Cargo tests.

Create and merge deterministic shards with:

```sh
python3 tools/item_matrix/matrix.py --write-shards /tmp/item-matrix-shards
python3 tools/item_matrix/matrix.py --single
python3 tools/item_matrix/matrix.py --shard 07/32
python3 tools/item_matrix/matrix.py --merge /tmp/item-matrix-shards/shard-*.json
```

Items are sorted by SHA-256 of the name and assigned round-robin to 32 shards, so every shard is populated and membership is stable. Merge validates each shard digest, exact membership, uniqueness, and complete coverage. Negative controls corrupt a shard, recompute its wrapper digest, and pass the full 32-shard set through the same merge validator; each returns nonzero:

```sh
python3 tools/item_matrix/matrix.py --shard 07/32 --negative-control delete-one
python3 tools/item_matrix/matrix.py --shard 07/32 --negative-control duplicate-one
python3 tools/item_matrix/matrix.py --shard 07/32 --negative-control empty-shard
```

# Item source matrix gate

`matrix.json` contains the 72 playable item names and keeps each mode's table status separate: `table_direct`, `table_closure`, or `not_in_table`. A direct table entry or table closure is a source-table fact, not proof that a player naturally received the item. Forced test events are labeled `injected_test_only`; natural pickup, controlled box pickup, synthetic evidence, and original-machine runtime remain separate fields.

The 11 texture-only names are negative fixtures. The gate checks that they do not occur in the playable-name registry and that `slot_icon` maps each to its expected icon ID. `unknownRocket` remains the `-1` fallback and is not part of the 11.

Run the metadata/oracle gate with:

```sh
python3 tools/item_matrix/matrix.py --verify-oracle
python3 tools/item_matrix/matrix.py --mode single
python3 tools/item_matrix/matrix.py --mode cross
python3 tools/item_matrix/matrix.py --mode full
```

The mode counts are 12 single-pack requirements, 9 additional cross-pack requirements, and 2 additional full requirements. `check-item-mode.py` performs these required-test assertions while running Cargo tests.

Create and merge deterministic shards with:

```sh
python3 tools/item_matrix/matrix.py --write-shards /tmp/item-matrix-shards
python3 tools/item_matrix/matrix.py --single
python3 tools/item_matrix/matrix.py --shard 07/32
python3 tools/item_matrix/matrix.py --merge /tmp/item-matrix-shards/shard-*.json
```

Items are sorted by SHA-256 of the name and assigned round-robin to 32 shards, so every shard is populated and membership is stable. Merge validates each shard digest, exact membership, uniqueness, and complete coverage. Negative controls return nonzero:

```sh
python3 tools/item_matrix/matrix.py --shard 07/32 --negative-control delete-one
python3 tools/item_matrix/matrix.py --shard 07/32 --negative-control duplicate-one
python3 tools/item_matrix/matrix.py --shard 07/32 --negative-control empty-shard
```

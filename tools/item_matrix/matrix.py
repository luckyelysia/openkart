#!/usr/bin/env python3
"""Validate item source states and produce deterministic 32-way matrix shards."""
from __future__ import annotations
import argparse
import hashlib
import json
import sys
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
MANIFEST = ROOT / 'matrix.json'
MODES = ('individual', 'team', 'story')
ICON_NEGATIVES = {'teamBooster':14,'rocket5':15,'ghost':16,'rollingBomb':19,'rollingCokeBomb':22,'drmad':23,'rollingInfectedBomb':29,'goldRocketForBoss':32,'straightRocket':73,'waterBombForBoss':74,'giantRobot':133}


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()


def digest(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def shard_assignments(items, count=32):
    # Hash order makes the assignment stable; round-robin keeps all 32 shards populated.
    ordered=sorted((item['name'] for item in items), key=lambda name:(hashlib.sha256(name.encode()).digest(),name))
    return {name:index % count for index,name in enumerate(ordered)}


def load():
    doc = json.loads(MANIFEST.read_text())
    items = doc.get('items', [])
    names = [item.get('name') for item in items]
    if len(items) != 72 or len(set(names)) != 72 or any(not name for name in names):
        raise ValueError('manifest must contain 72 unique named items')
    negatives = doc.get('icon_only_negative_examples', [])
    if {item.get('name'):item.get('slot_id') for item in negatives} != ICON_NEGATIVES:
        raise ValueError('manifest must contain the 11 canonical icon-only name/id negatives')
    if set(names) & set(ICON_NEGATIVES):
        raise ValueError('icon-only names must not be registered as playable items')
    for item in items:
        statuses = item.get('table_status', [])
        if [x.get('mode') for x in statuses] != list(MODES):
            raise ValueError(f"{item['name']}: all three mode statuses are required in order")
        if any(x.get('status') not in {'table_direct','table_closure','not_in_table'} for x in statuses):
            raise ValueError(f"{item['name']}: invalid table source status")
        if item.get('natural_drop') != 'not_established' or item.get('controlled_box') != 'not_established':
            raise ValueError(f"{item['name']}: injected or table evidence cannot claim pickup source")
        if item.get('forced_test_status') not in {'injected_test_only','not_run'}:
            raise ValueError(f"{item['name']}: invalid forced test status")
        if item.get('original_machine') != 'not_run':
            raise ValueError(f"{item['name']}: source set does not include original-machine runtime evidence")
    return doc


def verify_oracle():
    source=(Path(__file__).resolve().parents[2]/'crates/rules/src/race_items/identity.rs').read_text()
    block=source.split('items! {',1)[1].split('\n}',1)[0]
    playable=set(re.findall(r'=> \(\"([^\"]+)\",\s*\d+\)',block))
    slot=source.split('let id = match name {',1)[1].split('_ => return -1.',1)[0]
    matched=set(re.findall(r'\"([^\"]+)\"\s*=>',slot))
    if playable & set(ICON_NEGATIVES): raise ValueError('canonical icon-only name was added to Item::parse')
    if matched != set(ICON_NEGATIVES): raise ValueError('slot_icon match arm differs from canonical 11 names')
    for name, icon_id in ICON_NEGATIVES.items():
        if name == 'goldRocketForBoss':
            if 'Item::GoldRocket.slot_id()' not in slot: raise ValueError('goldRocketForBoss slot mapping changed')
        elif not re.search(r'\"'+re.escape(name)+r'\"\s*=>\s*'+str(icon_id)+r'\b',slot):
            raise ValueError(f'{name}: slot_icon id differs from {icon_id}')
    if 'Item::parse(name)' not in source or '_ => return -1.' not in source:
        raise ValueError('identity fallback contract changed')
    return {'negative_count':len(ICON_NEGATIVES),'parse':'None by absence from items! names','slot_icon':'source match arms verified','unknownRocket':'-1 fallback'}


def requirements(mode):
    base = ['item_media::sweep::all_item_stages', 'item_media::sweep::p3563_story_item_evidence_matches_catalog', 'item_media::sweep::p3563_grid_cloud_sources_cover_natural_states', 'item_media::sweep::p3563_optional_media_preserves_definitions_and_hit_motion', 'item_media::sweep::p3563_rocket_pair_never_grants_resistance', 'item_media::sweep::p3563_ordinary_and_area_emp', 'item_media::sweep::pack_inventory_consumes_one_press_and_binds_the_selected_variant', 'story::items::p3563_story_npc_schedule_keeps_players_pool_separate', 'story::items::stage_tests::p3563_stage_items', 'story::items::story_p3563_pack', 'world_session::m1_world::grid_item_motion_escape_and_rewind', 'world_session::m1_world::shared_grid_equipment_uses_the_selected_rider_for_every_slot']
    cross = ['story::items::story_item_identity_does_not_require_an_engine_grade', 'story::items::stage_tests::story_npc_schedule_keeps_the_players_pool_separate_in_both_packs', 'item_media::sweep::emp::concurrent_pickups_ignore_seat_order', 'item_media::sweep::emp::emp_distinguishes_ordinary_and_area_drag', 'item_media::sweep::magnet_rewards_can_strike_during_launch::p2626', 'item_media::sweep::area_ufo_uses_the_rank_pool_and_the_recipients_bonus', 'item_media::sweep::optional_media_preserves_definitions_and_hit_motion', 'item_media::sweep::rocket_pair_never_grants_resistance_in_either_pack', 'item_media::sweep::story_npc_schedule_loads_all_item_missions']
    full = ['world::scene::classic_camera_tests::item_scene_sweep::item_scene_sweep', 'world::scene::view_prepare::tests::desktop_item_playback_uses_the_simulation_epoch_and_leaves_world_sources_alone']
    return base + (cross if mode in {'cross','full'} else []) + (full if mode == 'full' else [])


def shard_payload(doc, index):
    assignments=shard_assignments(doc['items'])
    entries = sorted((i for i in doc['items'] if assignments[i['name']] == index), key=lambda i:i['name'])
    return {'shard': index, 'shards':32, 'items':entries, 'names': [i['name'] for i in entries]}


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--mode', choices=('single','cross','full'))
    p.add_argument('--verify-oracle', action='store_true')
    p.add_argument('--single', action='store_true', help='emit the unsharded full-matrix digest')
    p.add_argument('--shard', metavar='INDEX/32')
    p.add_argument('--merge', nargs='*', metavar='SHARD.json')
    p.add_argument('--negative-control', choices=('delete-one','duplicate-one','empty-shard'))
    p.add_argument('--write-shards', type=Path)
    p.add_argument('--print-requirements', action='store_true')
    a=p.parse_args()
    try:
        doc=load()
        if a.verify_oracle:
            print(json.dumps(verify_oracle(),sort_keys=True))
        if a.print_requirements:
            print(json.dumps({'single':requirements('single'),'cross':requirements('cross'),'full':requirements('full')},indent=2))
        if a.write_shards:
            a.write_shards.mkdir(parents=True,exist_ok=True)
            for n in range(32):
                payload=shard_payload(doc,n)
                wrapped={'payload':payload,'sha256':digest(payload)}
                (a.write_shards/f'shard-{n:02d}.json').write_text(json.dumps(wrapped,ensure_ascii=False,sort_keys=True,indent=2)+'\n')
        if a.shard:
            left,right=a.shard.split('/')
            if int(right)!=32 or not 0<=int(left)<32: raise ValueError('shard must be INDEX/32 with INDEX 0..31')
            payload=shard_payload(doc,int(left))
            if a.negative_control=='empty-shard': payload['items']=[]; payload['names']=[]
            elif a.negative_control=='delete-one' and payload['items']:
                payload['items'].pop(); payload['names'].pop()
            elif a.negative_control=='duplicate-one' and payload['items']:
                payload['items'].append(payload['items'][0]); payload['names'].append(payload['names'][0])
            elif a.negative_control:
                raise ValueError(f'negative control {a.negative_control} cannot be applied to shard {left}')
            out={'payload':payload,'sha256':digest(payload)}
            print(json.dumps(out,ensure_ascii=False,sort_keys=True))
            if a.negative_control: return 1
        if a.single:
            result={'items':sorted(doc['items'],key=lambda i:i['name'])}
            print(json.dumps({'count':72,'sha256':digest(result)},sort_keys=True))
        if a.merge is not None:
            if len(a.merge)!=32: raise ValueError(f'merge requires exactly 32 shard files, got {len(a.merge)}')
            parts=[json.loads(Path(f).read_text()) for f in a.merge]
            if sorted(x['payload']['shard'] for x in parts)!=list(range(32)): raise ValueError('merge requires each shard index exactly once')
            combined=[]
            for part in parts:
                payload=part['payload']
                if payload['shards']!=32 or digest(payload)!=part['sha256']: raise ValueError('shard digest mismatch')
                if not payload['items']: raise ValueError(f"shard {payload['shard']} is empty")
                expected=shard_payload(doc,payload['shard'])
                if payload!=expected: raise ValueError(f"shard {payload['shard']} does not match expected shard set")
                combined.extend(payload['items'])
            if sorted(i['name'] for i in combined)!=sorted(i['name'] for i in doc['items']) or len({i['name'] for i in combined})!=72:
                raise ValueError('merged item set differs from manifest')
            result={'items':sorted(combined,key=lambda i:i['name'])}
            single={'items':sorted(doc['items'],key=lambda i:i['name'])}
            print(json.dumps({'count':72,'sha256':digest(result),'matches_single':result==single},sort_keys=True))
            if result!=single: raise ValueError('single and merged item sets differ')
        if a.mode:
            names=requirements(a.mode)
            print(json.dumps({'mode':a.mode,'required_count':len(names),'required':names},sort_keys=True))
        if a.negative_control and not a.shard: raise ValueError('negative controls require --shard')
    except (ValueError,KeyError,IndexError,json.JSONDecodeError) as e:
        print(f'error: {e}',file=sys.stderr)
        return 2
    return 0

if __name__=='__main__': raise SystemExit(main())

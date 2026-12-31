#!/usr/bin/env python3
"""Validate item source states and produce deterministic 32-way matrix shards."""
from __future__ import annotations
import argparse
import hashlib
import json
import sys
import re
import importlib.util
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
    if len(negatives)!=11 or len({item.get('name') for item in negatives})!=11 or {item.get('name'):item.get('slot_id') for item in negatives} != ICON_NEGATIVES:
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


# Match only complete character literals so lifetimes such as &'static stay visible.
RUST_TOKEN = re.compile(
    r'//[^\n]*|/\*|\b[bc]?r(?P<hashes>#*)"|(?P<string>(?:\b[bc])?")'
    r"|(?:\bb)?'(?:[^'\\\n\r]|\\(?:x[\da-fA-F]{2}|u\{[\da-fA-F_]+\}|.))'"
)
BLOCK_DELIMITER = re.compile(r'/\*|\*/')
STRING_BODY = re.compile(r'(?:[^"\\]|\\.)*"', re.S)


def rust_source_views(text):
    """Keep matching offsets in the comment-free source and the structural view."""
    clean = list(text)
    code = list(text)
    end = 0
    while token := RUST_TOKEN.search(text, end):
        start, end = token.span()
        is_comment = text[start] == '/'
        if token[0] == '/*':
            depth = 1
            for delimiter in BLOCK_DELIMITER.finditer(text, end):
                depth += 1 if delimiter[0] == '/*' else -1
                if not depth:
                    end = delimiter.end()
                    break
            else:
                raise ValueError('unterminated Rust block comment')
        elif token['hashes'] is not None:
            closing = '"' + token['hashes']
            close = text.find(closing, end)
            if close < 0:
                raise ValueError('unterminated Rust raw string')
            end = close + len(closing)
        elif token['string']:
            body = STRING_BODY.match(text, end)
            if body is None:
                raise ValueError('unterminated Rust string')
            end = body.end()

        # Literals remain tokens, so an extra literal cannot pass as whitespace.
        code[start:end] = re.sub(r'[^\n]', ' ' if is_comment else '@', text[start:end])
        if is_comment:
            clean[start:end] = code[start:end]
    return ''.join(clean), ''.join(code)


def require_unique_source_markers(source):
    markers=(
        ('items! invocation',r'\bitems!\s*\{',1),
        ('Item::parse method',r'\bpub\s+fn\s+parse\s*\(name:\s*&str\)',1),
        ('slot_id method',r'\bpub\s+const\s+fn\s+slot_id\s*\(self\)',1),
        ('slot_icon method',r'\bpub\s+fn\s+slot_icon\s*\(name:\s*&str\)',1),
        ('items! macro definition',r'\bmacro_rules!\s+items\b',1),
    )
    for label,pattern,count in markers:
        if len(re.findall(pattern,source))!=count:
            raise ValueError(f'{label} must appear exactly once')
    for marker in ('items! {','pub fn parse(name: &str)','pub const fn slot_id(self)','pub fn slot_icon(name: &str)'):
        position=source.find(marker)
        if position<0: raise ValueError(f'missing source marker: {marker}')
        prefix=source[:position].rstrip()
        if re.search(r'#\s*\[\s*cfg\b.*\]\s*$',prefix,re.S):
            raise ValueError(f'{marker} is disabled by an immediately preceding cfg attribute')


def braced_body(code, marker):
    match = re.search(r'\b' + re.escape(marker) + r'\s*\{', code)
    if match is None:
        raise ValueError(f'missing body for source marker: {marker}')
    depth = 1
    for i in range(match.end(), len(code)):
        if code[i] == '{':
            depth += 1
        elif code[i] == '}':
            depth -= 1
            if depth == 0:
                return slice(match.end(), i)
    raise ValueError(f'unclosed body for source marker: {marker}')


def parse_item_macro(body):
    entry=re.compile(r'\s*([A-Za-z][A-Za-z0-9_]*)\s*=>\s*\(\s*"((?:\\.|[^"\\])+)"\s*,\s*(\d+)\s*\)\s*,')
    entries=[]; pos=0
    while pos<len(body):
        if body[pos:].strip()=='': pos=len(body); break
        match=entry.match(body,pos)
        if match is None: raise ValueError(f'unparsed or malformed items! macro text at offset {pos}')
        entries.append((match.group(1),json.loads('"'+match.group(2)+'"'),int(match.group(3))))
        pos=match.end()
    if len(entries)!=72 or len({name for _,name,_ in entries})!=72:
        raise ValueError('items! macro must contain exactly 72 unique entries')
    return entries


def parse_slot_arms(body):
    entry=re.compile(r'\s*(?:"((?:\\.|[^"\\])+)"\s*=>\s*(\d+|Item::[A-Za-z][A-Za-z0-9_]*\.slot_id\(\))\s*,|_\s*=>\s*return\s*(-?\d+(?:\.\d*)?)\s*,)')
    arms=[]; fallback=[]; order=[]; pos=0
    while pos<len(body):
        if body[pos:].strip()=='': pos=len(body); break
        match=entry.match(body,pos)
        if match is None: raise ValueError(f'unparsed or malformed slot_icon match text at offset {pos}')
        if match.group(1) is not None:
            arms.append((json.loads('"'+match.group(1)+'"'),match.group(2)))
            order.append('name')
        else:
            fallback.append(match.group(3))
            order.append('fallback')
        pos=match.end()
    if len(arms)!=11 or len(dict(arms))!=11 or dict(arms).keys()!=ICON_NEGATIVES.keys():
        raise ValueError('slot_icon match must contain exactly the 11 canonical unique name arms')
    expected={name:(f'Item::GoldRocket.slot_id()' if name=='goldRocketForBoss' else str(icon_id)) for name,icon_id in ICON_NEGATIVES.items()}
    if dict(arms)!=expected: raise ValueError('slot_icon name/id arms differ from their exact expected expressions')
    if fallback!=['-1.']: raise ValueError('slot_icon unknown-name fallback must remain exactly -1.')
    if not order or order[-1]!='fallback': raise ValueError('slot_icon unknown-name fallback must be the final match arm')
    return dict(arms)


def verify_oracle(doc, source=None, checker_module=None):
    if source is None: source=(Path(__file__).resolve().parents[2]/'crates/rules/src/race_items/identity.rs').read_text()
    clean, code = rust_source_views(source)
    require_unique_source_markers(code)
    entries = parse_item_macro(clean[braced_body(code, 'items!')])
    playable={name for _,name,_ in entries}
    matrix_names={item['name'] for item in doc['items']}
    if matrix_names!=playable:
        raise ValueError(f'matrix names differ from Item::parse registry: missing={sorted(playable-matrix_names)} extra={sorted(matrix_names-playable)}')
    macro = code[braced_body(code, 'macro_rules! items')]
    # Registry IDs identify items on the wire. Two different items share
    # the cola rocket texture, so only the icon lookup may alias them.
    ids = {kind: item_id for kind, _, item_id in entries}
    if len(set(ids.values())) != len(entries) or (ids.get('CokeRocket'), ids.get('CokeRocketWorldCup')) != (30, 39):
        raise ValueError('item IDs must remain distinct even for shared icons')
    item_id_body = macro[braced_body(macro, 'pub const fn item_id(self) -> u8')]
    if not re.fullmatch(r'\s*match\s+self\s*\{\s*\$\(Self::\$kind\s*=>\s*\$id\),\+\s*\}\s*', item_id_body):
        raise ValueError('item_id must return the registered ID')
    slot_id_body = macro[braced_body(macro, 'pub const fn slot_id(self) -> u8')]
    shared = re.fullmatch(
        r'\s*match\s+self\s*\{\s*Self::(\w+)\s*=>\s*Self::(\w+)\.item_id\(\)\s*,'
        r'\s*_\s*=>\s*self\.item_id\(\)\s*,?\s*\}\s*', slot_id_body
    )
    if not shared or tuple(ids.get(kind) for kind in shared.groups()) != (39, 30):
        raise ValueError('slot_id must preserve the shared cola rocket icon')
    parse_body = macro[braced_body(macro, 'pub fn parse(name: &str) -> Option<Self>')]
    if re.fullmatch(r'\s*match\s+name\s*\{\s*\$\(\$name\s*=>\s*Some\(Self::\$kind\),\)\+\s*_\s*=>\s*None\s*\}\s*',parse_body) is None:
        raise ValueError('Item::parse match arms or None fallback changed')
    slot_range = braced_body(code, 'pub fn slot_icon(name: &str) -> f64')
    slot_body = code[slot_range]
    shape=re.fullmatch(r'\s*if\s+let\s+Some\(item\)\s*=\s*Item::parse\(name\)\s*\{\s*return\s+f64::from\(item\.slot_id\(\)\)\s*;\s*\}\s*let\s+id\s*=\s*match\s+name\s*\{(?P<arms>.*)\}\s*;\s*(?P<tail>.*?)\s*',slot_body,re.S)
    if shape is None: raise ValueError('slot_icon function structure changed')
    if ids.get('GoldRocket')!=32: raise ValueError('GoldRocket item slot ID must remain 32')
    parse_slot_arms(clean[slot_range][slice(*shape.span('arms'))])
    if re.fullmatch(r'f64::from\(id\)',shape.group('tail').strip()) is None:
        raise ValueError('slot_icon final return expression changed')
    base=requirements('single',validate=False)
    expanded_cross=requirements('cross',validate=False)
    expanded_full=requirements('full',validate=False)
    cross=expanded_cross[len(base):]
    full=expanded_full[len(base)+len(cross):]
    verify_checker_requirements(base,cross,full,checker_module)
    return {'playable_count':len(playable),'negative_count':len(ICON_NEGATIVES),'required_counts':[len(base),len(cross),len(full)],'parse':'fully consumed macro and match arms verified','slot_icon':'fully consumed match and exact return verified'}


def requirements(mode, validate=True):
    base = ['item_media::sweep::all_item_stages', 'item_media::sweep::p3563_story_item_evidence_matches_catalog', 'item_media::sweep::p3563_grid_cloud_sources_cover_natural_states', 'item_media::sweep::p3563_optional_media_preserves_definitions_and_hit_motion', 'item_media::sweep::p3563_rocket_pair_never_grants_resistance', 'item_media::sweep::p3563_ordinary_and_area_emp', 'item_media::sweep::pack_inventory_consumes_one_press_and_binds_the_selected_variant', 'story::items::p3563_story_npc_schedule_keeps_players_pool_separate', 'story::items::stage_tests::p3563_stage_items', 'story::items::story_p3563_pack', 'world_session::m1_world::grid_item_motion_escape_and_rewind', 'world_session::m1_world::shared_grid_equipment_uses_the_selected_rider_for_every_slot']
    cross = ['story::items::story_item_identity_does_not_require_an_engine_grade', 'story::items::stage_tests::story_npc_schedule_keeps_the_players_pool_separate_in_both_packs', 'item_media::sweep::emp::concurrent_pickups_ignore_seat_order', 'item_media::sweep::emp::emp_distinguishes_ordinary_and_area_drag', 'item_media::sweep::magnet_rewards_can_strike_during_launch::p2626', 'item_media::sweep::area_ufo_uses_the_rank_pool_and_the_recipients_bonus', 'item_media::sweep::optional_media_preserves_definitions_and_hit_motion', 'item_media::sweep::rocket_pair_never_grants_resistance_in_either_pack', 'story::items::stage_tests::story_prizes_require_an_exact_shield_token', 'story::items::stage_tests::story_cloud_crossings_follow_the_cast_variant', 'item_media::sweep::contact::ordinary_siren_contact_and_next_pickup_replay', 'item_media::sweep::story_npc_schedule_loads_all_item_missions']
    full = [
        'world::scene::classic_camera_tests::item_scene_sweep::item_scene_sweep',
        'world::scene::view_prepare::tests::desktop_item_playback_uses_the_simulation_epoch_and_leaves_world_sources_alone',
        'room::native::tests::shared_rider_defaults_and_recording_round_trip',
        'room::native::tests::shared_rider_changes_authoritative_pickup_and_admission',
        'room::native::tests::omitted_box_list_uses_course_markers_and_keeps_item_play_enabled',
        'room::native::tests::item_room_transfers_authoritative_view_with_track_markers',
        'room::native::tests::native_client_and_automatic_driver_agree_through_team_settlement',
        'room::m6::m7_m6_faults',
    ]
    if validate:
        verify_checker_requirements(base, cross, full)
    return base + (cross if mode in {'cross','full'} else []) + (full if mode == 'full' else [])



def verify_checker_requirements(base, cross, full, checker_module=None):
    if checker_module is None:
        checker_path=Path(__file__).resolve().parents[1]/'check-item-mode.py'
        spec=importlib.util.spec_from_file_location('openkart_check_item_mode',checker_path)
        if spec is None or spec.loader is None: raise ValueError('cannot import check-item-mode.py')
        checker_module=importlib.util.module_from_spec(spec)
        spec.loader.exec_module(checker_module)
    expected=(
        ('single',base,list(checker_module.REQUIRED_P3563)),
        ('cross',base+cross,list(checker_module.REQUIRED_P3563)+list(checker_module.REQUIRED_CROSS_PACK)),
        ('full', base + cross + full,
         list(checker_module.REQUIRED_P3563) + list(checker_module.REQUIRED_CROSS_PACK)
         + list(checker_module.REQUIRED_FULL_EXTRA) + list(checker_module.REQUIRED_DIRECT)),
    )
    for mode,actual,authoritative in expected:
        if actual!=authoritative or len(authoritative)!=len(set(authoritative)):
            raise ValueError(f'{mode} required test list differs from active check-item-mode.py values or contains duplicates')

def shard_payload(doc, index):
    assignments=shard_assignments(doc['items'])
    entries = sorted((i for i in doc['items'] if assignments[i['name']] == index), key=lambda i:i['name'])
    return {'shard': index, 'shards':32, 'items':entries, 'names': [i['name'] for i in entries]}



def merge_shards(doc, parts):
    if len(parts)!=32: raise ValueError(f'merge requires exactly 32 shard files, got {len(parts)}')
    if sorted(part['payload']['shard'] for part in parts)!=list(range(32)):
        raise ValueError('merge requires each shard index exactly once')
    combined=[]
    for part in parts:
        payload=part['payload']
        if payload['shards']!=32 or digest(payload)!=part['sha256']: raise ValueError('shard digest mismatch')
        if not payload['items']: raise ValueError(f"shard {payload['shard']} is empty")
        if payload!=shard_payload(doc,payload['shard']): raise ValueError(f"shard {payload['shard']} does not match expected shard set")
        combined.extend(payload['items'])
    expected_names={item['name'] for item in doc['items']}
    actual_names=[item['name'] for item in combined]
    if len(actual_names)!=72 or len(set(actual_names))!=72 or set(actual_names)!=expected_names:
        raise ValueError('merged item set differs from manifest')
    result={'items':sorted(combined,key=lambda item:item['name'])}
    single={'items':sorted(doc['items'],key=lambda item:item['name'])}
    if result!=single: raise ValueError('single and merged item sets differ')
    return result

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
        oracle_result=verify_oracle(doc)
        requirements('single')
        requirements('cross')
        requirements('full')
        if a.verify_oracle:
            print(json.dumps(oracle_result,sort_keys=True))
        if a.print_requirements:
            print(json.dumps({'single':requirements('single'),'cross':requirements('cross'),'full':requirements('full')},indent=2))
        if a.write_shards:
            a.write_shards.mkdir(parents=True,exist_ok=True)
            for n in range(32):
                payload=shard_payload(doc,n)
                wrapped={'payload':payload,'sha256':digest(payload)}
                (a.write_shards/f'shard-{n:02d}.json').write_text(json.dumps(wrapped,ensure_ascii=False,sort_keys=True,indent=2)+'\n')
        if a.negative_control:
            if not a.shard: raise ValueError('negative controls require --shard')
            left,right=a.shard.split('/')
            if int(right)!=32 or not 0<=int(left)<32: raise ValueError('shard must be INDEX/32 with INDEX 0..31')
            parts=[]
            for index in range(32):
                payload=shard_payload(doc,index)
                if index==int(left):
                    if a.negative_control=='empty-shard': payload['items']=[]; payload['names']=[]
                    elif a.negative_control=='delete-one' and payload['items']:
                        payload['items'].pop(); payload['names'].pop()
                    elif a.negative_control=='duplicate-one' and payload['items']:
                        payload['items'].append(payload['items'][0]); payload['names'].append(payload['names'][0])
                    else: raise ValueError(f'negative control {a.negative_control} cannot be applied to shard {left}')
                parts.append({'payload':payload,'sha256':digest(payload)})
            merge_shards(doc,parts)
            raise ValueError(f'negative control {a.negative_control} unexpectedly passed the merge path')
        if a.shard:
            left,right=a.shard.split('/')
            if int(right)!=32 or not 0<=int(left)<32: raise ValueError('shard must be INDEX/32 with INDEX 0..31')
            payload=shard_payload(doc,int(left))
            print(json.dumps({'payload':payload,'sha256':digest(payload)},ensure_ascii=False,sort_keys=True))
        if a.single:
            result={'items':sorted(doc['items'],key=lambda i:i['name'])}
            print(json.dumps({'count':72,'sha256':digest(result)},sort_keys=True))
        if a.merge is not None:
            parts=[json.loads(Path(filename).read_text()) for filename in a.merge]
            result=merge_shards(doc,parts)
            print(json.dumps({'count':72,'sha256':digest(result),'matches_single':True},sort_keys=True))
        if a.mode:
            names=requirements(a.mode)
            print(json.dumps({'mode':a.mode,'required_count':len(names),'required':names},sort_keys=True))
        if a.negative_control and not a.shard: raise ValueError('negative controls require --shard')
    except (ValueError,KeyError,IndexError,json.JSONDecodeError) as e:
        print(f'error: {e}',file=sys.stderr)
        return 2
    return 0

if __name__=='__main__': raise SystemExit(main())

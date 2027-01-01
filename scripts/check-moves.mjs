// Read-only cross-check of the reviewed state list. Never import new states by move order.
import {readFile} from 'node:fs/promises'
import {setTimeout as delay} from 'node:timers/promises'
import assert from 'node:assert/strict'

const root = new URL('../', import.meta.url)
const local = path => readFile(new URL(path, root), 'utf8')
const lab = 'https://raw.githubusercontent.com/TimesUp94/spaghettilab/258969349a9865842874ef7fbd312908940217b6/tools/ggst_logger/dataset/'
const strive = 'https://raw.githubusercontent.com/ENVYFGC/StriveLabs/6f61c8e061095e647f2f1507da8139fb4ad193f1/'
const cargo = 'https://www.dustloop.com/wiki/api.php?action=cargoquery&tables=MoveData_GGST&fields=chara%2Cinput%2Cname&order_by=MoveData_GGST._rowID&limit=500&format=json'

async function load(url) {
  const response = await fetch(url, {signal: AbortSignal.timeout(30000)})
  if (!response.ok) throw Error(url + ' returned ' + response.status)
  return response.text()
}

async function dustloop() {
  const entries = new Map()
  for (let offset = 0; offset < 5000; offset += 500) {
    if (offset) await delay(1000)
    const {cargoquery} = JSON.parse(await load(cargo + '&offset=' + offset))
    for (const {title: {chara, input, name}} of cargoquery) {
      if (!entries.has(chara)) entries.set(chara, new Map())
      const moves = entries.get(chara)
      if (!moves.has(input)) moves.set(input, new Set())
      moves.get(input).add(name)
    }
    if (cargoquery.length < 500) return entries
  }
  throw Error('Dustloop response exceeded the page limit')
}

async function roster(path, key) {
  const list = (await local(path)).split('const ' + key + ':')[1].split('= [')[1].split('];')[0]
  return [...list.matchAll(/"([^"]+)"/g)].map(m => m[1])
}

// Manual corroboration of Lab's inferred inputs, never a source of additional retail moves.
// https://github.com/WistfulHopes/Guilty-Gear-Strive-Plus/tree/065ed98f8005c91ceb700eb68b4183931f60fd4f
// BBS_<code>.txt, line of each matching move declaration. The mod also changes some inputs.
const corroborated = {
  MAY: {IrukasanTateC:520, IrukasanTateD:556, IrukasanYokoC:567, IrukasanYokoD:577, OverHeadKiss:629, Yamada:683, AirGoshogawara:711},
  CHP: {AlphaBlade:747, AlphaBlade_yoko:757, AirAlphaBlade:767, AirAlphaBlade_yoko:778, Sushi:790, Sukiyaki:808, Banzai:821, BetaBlade:834, AirBetaBlade:846, Genrouzan:921, ZanseiRouga:1173},
  POT: {GarudaImpact:754, Giganter:778},
  ZAT: {InviteHell:804, DrunkerdShade:844, EddieSummonA:854, EddieSummonB:865, EddieSummonC:876, EddieSummonD:897, BreakTheLaw:990, DamnedFang:998, Amorphous:1011, SunVoid:1024, SunVoid_Air:1038},
  RAM: {ShirudoAir:636, Falstelo:900},
  GIO: {Special2_land:1029, Special2_air:1040},
  INO: {Megalomania:887},
  GLD: {Minigun:612, Drone:624},
  JKO: {SummonGhostA:1004, AtkOrderGhost:1042, JibakuGhost:1085, AtemiGhost:1128, KickGhost:1171, ElysionDriver:1446},
  COS: {Decoy:931, Mark:940},
  TST: {TST_Special1:861, TST_Special2:888, TST_Special7:952, TST_Special8:979, TST_Special9:990, TST_Ultimate1:1001, TST_Ultimate2:1014},
}

function evidence(code, state, move, effects) {
  if (!move.flags.includes('inferred')) {
    // Lab's moves.py identifies pattern 7 by elimination despite the inputs flag.
    assert(!/Swing_pattern7$/.test(state))
    return ['verified','inputs','dustloop'].find(flag => move.flags.includes(flag)) ?? 'listed'
  }
  if (corroborated[code]?.[state]) return 'corroborated'
  if (code === 'BGT' && /^(KSMH|FallAtk|StarShip|YOYO_(236|214)[SH]_(Land|Air))$/.test(state)) return 'legacy'
  if (code === 'BGT' && /^KSMH_[KP]$/.test(state)) {
    assert.equal(move.notation, '236K~' + state.at(-1))
    return 'named'
  }
  if (code === 'DZY' && /^DZY_Special4_(S|HS)$/.test(state)) {
    assert(effects.includes('sword_del0' + (state.endsWith('_S') ? '1' : '2') + '\tDZY Special 4 ' + state.slice(13)))
    return 'sword'
  }
  if (code === 'JHN' && /^(Air)?MistFiner_Attack_[ABC]$/.test(state)) {
    const button = {A:'P', B:'K', C:'S'}[state.at(-1)]
    assert.equal(move.notation, (state.startsWith('Air') ? 'j.' : '') + '214]' + button + '[')
    return 'named'
  }
  const key = text => text.toLowerCase().replace(/[^a-z0-9]/g, '')
  const base = state.replace(/_Land$/, '').replace(/_?Air$/, '').replace(/_Add$/, 'FollowUp')
  const air = state !== base && state.endsWith('Air') ? 'Air' : ''
  assert.equal(key(move.name), key(air + base), code + ' ' + state + ' needs independent evidence')
  return 'named'
}

function checkDustloop(moves, state, input, name) {
  if (state === 'Arisugawa') {
    assert.equal(input, '214P/K')
    for (const button of 'PK') assert.deepEqual([...moves.get('214' + button)], [button + ' ' + name], state)
    return
  }
  if (state === 'Draw_or_Discard' || state === 'Draw_or_Discard_air') {
    const air = state.endsWith('_air')
    assert.equal(input, air ? 'j.214X' : '214X')
    assert.equal(name, air ? 'Air Draw or Discard' : 'Draw or Discard')
    for (const action of ['Draw', 'Discard']) assert.deepEqual([...moves.get('214X (' + action + ')')], [action])
    return
  }
  if (['ABS_Special_02_Land','ABS_Special_03'].includes(state)) {
    for (const level of [1,2,3]) assert(moves.has(input + ' Level ' + level), state)
    return
  }
  if (state === 'Kuebiko') {
    assert.equal(input, '214P/K/S')
    assert.equal(name, 'Scarecrow')
    for (const button of 'PKS') {
      assert.deepEqual([...moves.get('214' + button)], [button + ' ' + name], state)
    }
    return
  }
  let command = state === 'TST_Special6' ? input.replace(/^j\./, '') : input
  if (state.startsWith('YOYO_')) command = input.replace(/^j\./, '').replace(/^214[SH]$/, '214S/H')
  if (state.startsWith('ELP_Special1_')) command = input.slice(0, -1) + 'S/H'
  if (state === 'Magic_air') command = '236X'
  if (state === 'GLD_Ultimate2' || state === 'Drone') command += ' Level 1'
  const names = moves.get(command)
  assert.equal(names?.size, 1, state + ' ' + command)
  let [expected] = names
  if (/Swing_pattern\d$/.test(state) || state === 'GLD_Ultimate2' || state === 'Drone') expected = expected.split(' (')[0]
  if (/^(VaporThrust[CD]|AirStunEdge[12])$/.test(state)) expected = expected.replace(/\b[SH] /, '')
  if (state === 'TST_Special6') expected = 'Air ' + expected
  if (state === 'Rensen_Bomb_Just') expected += ' (Just)'
  if (state === 'EddieSurround') expected = expected.replaceAll('"', '')
  if (state === 'KAO_SP02_HF_Add' || state === 'KAO_SP11_NE_Add') {
    assert.equal(expected, 'Follow-up Attack')
    expected = moves.get(input.split('~')[0]).values().next().value + ' follow-up'
  }
  assert.equal(name, expected, state + ' ' + command)
}

const fixed = await roster('src/catalog.rs', 'CHARACTERS')
const manifest = JSON.parse(await local('data/roster.json'))
assert.equal(manifest.version, 1)
assert(manifest.characters.every((f, i) => f.id === i))
const fighters = manifest.characters.map(f => f.name)
assert.deepEqual(fighters.slice(0, fixed.length), fixed)
const names = manifest.characters.map(f => f.dustloop)
const raw = await local('data/moves.json')
assert(Buffer.byteLength(raw) <= 512 * 1024)
const book = JSON.parse(raw)
assert.deepEqual(Object.keys(book).sort(), ['hints', 'moves', 'revision', 'variants', 'version'])
assert.equal(book.version, 1)
assert(Number.isInteger(book.revision) && book.revision > 0 && book.revision <= 0xffffffff)
const {variants} = book
const keys = new Set()
for (const variant of variants) {
  assert.equal(variant.length, 3)
  const [key, label, members] = variant
  assert(/^\w{1,26}$/.test(key) && label && !keys.has(key))
  keys.add(key)
  assert(members.length && new Set(members).size === members.length && members.every(f => fighters.includes(f)))
}
function entries(list) {
  let previous = ''
  return list.map(row => {
    assert.equal(row.length, 3)
    const [fighter, state, label] = row
    const key = fighter + ' ' + state
    assert(fighters.includes(fighter) && /^\w{1,32}$/.test(state) && key > previous, key)
    previous = key
    const parts = label.split('  ')
    assert.equal(parts.length, 2, key)
    assert(parts.every(part => part.length && part.trim() === part), key)
    return [fighter, state, ...parts]
  })
}
const rows = entries(book.moves)
const inferred = entries(book.hints)
const data = JSON.parse(await load(lab + 'moves.json'))
assert.equal(data.common.NmlAtkThrow[1], 'Ground Throw')
assert.equal(data.common.NmlAtkAirThrow[1], 'Air Throw')
const labels = await load(strive + 'include/core/effect_moves.h')
const effects = await load(strive + 'ue4ss/StriveLabs_colors/effect_uses.txt')
const dust = await dustloop()
const aliases = {Ino:'I-No', Jacko:'Jack-O', HappyChaos:'Happy Chaos', Zato:'Zato-1'}
const counts = {}
const reviewed = {
  'A.B.A': ['ABA_SP1_Land', 'ABA_SP1_Land_Moroha', 'ABA_SP2', 'ABA_SP3', 'ABA_SP3_Moroha',
    'ABA_SP5', 'ABA_SP5_Moroha', 'ABA_SP6', 'ABA_SP6_Moroha', 'ABA_SP7', 'ABA_SP8',
    'ABA_SP1_Air_Moroha', 'ABA_SP2_Moroha', 'ABA_ULT2'],
  Asuka: ['PhysicalLaw', 'Draw_or_Discard', 'Draw_or_Discard_air'],
  Bridget: ['KillMachine_Land', 'Rolling'],
  Elphelt: ['ELP_Special3_Start_easy_2nd'],
  Ino: ['Kyouai'],
  Jam: ['USG_Special_01', 'USG_Special_01_Air', 'USG_Special_02', 'USG_Special_02_Air',
    'USG_Special_03', 'USG_Special_03_Air', 'USG_Special_04', 'USG_Special_05', 'USG_Special_07', 'USG_Special_08'],
  May: ['Arisugawa', 'IrukasanJump'],
  'Robo-Ky': ['ABS_Special_02_Land', 'ABS_Special_03', 'ABS_Special_04'],
  Ky: ['Lightning'],
  Unika: ['UNI_SP00_Edge', 'UNI_SP03_Dipper', 'UNI_SP04_Sever', 'UNI_SP05_Slash', 'UNI_ULT00_MDBuster'],
  Faust: ['NiceShot', 'Kuebiko', 'Hikimodoshi'],
}
// These retail commands are missing or marked unresolved in the pinned dataset.
const retail = {
  'Testament TST_Special5': '214K',
  'Testament TST_Special6': 'j.214K',
  'Bridget LoopTheLoop': '632146S',
  'Faust SugoiNaNaNaNanigaDerukana': '236236236P',
}
const followUps = {
  'Lucy NmlAtk2C_2nd': '2SS',
  'Elphelt NmlAtk5D_2nd': '5HH',
  'Faust NmlAtk5D2nd': '5HH',
  'Bridget NmlAtk5D_2nd': 'H',
  'Unika NmlAtkC_2C': 'S~2S',
  'Unika NmlAtkD_2D': 'H~2H',
  'Unika NmlAtkD_5D': 'H~5H',
}
const totals = {hint: 0, additional: 0, nonmove: 0}
function gapKind(state, move, tentative) {
  if (tentative.has(state)) return 'hint'
  if (/exe(?:_Far)?$/i.test(state) || move.category === 'other' && move.flags.includes('nonattack')) return 'nonmove'
  return 'additional'
}
for (const [id, fighter] of fighters.entries()) {
  const moves = dust.get(names[id])
  assert(moves?.has('6D or 4D') && moves.has('j.6D or j.4D'), fighter)
  assert(moves.get('j.XX during Homing Jump')?.has('Finish Blow'), fighter)
  if (['Faust', 'Ino', 'Ky', 'May', 'Zato'].includes(fighter)) assert(moves.get('ch6D')?.has('Counter Blitz'), fighter)
  const inputs = new Set([...moves.keys()].map(input => input.split(' Level ')[0]))
  for (const cmd of '5P 5K c.S f.S 5H 5D 2P 2K 2S 2H 2D 6P 6H j.P j.K j.S j.H j.D'.split(' ')) {
    const present = fighter !== 'HappyChaos' || !['2H', '6H'].includes(cmd)
    assert.equal(inputs.has(cmd), present, fighter + ' ' + cmd)
    if (fighter === 'A.B.A') assert(inputs.has('JR ' + cmd))
  }
  if (fighter === 'Leo') for (const key of 'PKSHD') assert(inputs.has('bt.' + key))
  for (const [, label, members] of variants) {
    const input = label === 'f.S follow-up' ? 'f.SS' : label
    assert.equal(inputs.has(input), members.includes(fighter), fighter + ' ' + input)
  }
  const character = aliases[fighter] ?? fighter
  const source = data.moves[character]
  const code = Object.keys(data.characters.codes).find(k => data.characters.codes[k] === character)
  const selected = rows.filter(([f]) => f === fighter)
  const possible = inferred.filter(([f]) => f === fighter)
  const tentative = new Set(possible.map(r => r[1]))
  assert.equal(tentative.size, possible.length)
  for (const [, state, input, name] of possible) {
    assert(source[state].flags.includes('inferred'), state)
    assert.equal(source[state].notation, input, state)
    assert(!selected.some(r => r[1] === state), state)
    if (fighter === 'Robo-Ky' && name === 'Level unknown') {
      for (const level of [1,2,3]) assert(moves.has(input + ' Level ' + level), state)
    } else {
      assert.deepEqual([...moves.get(input)], [name], state)
    }
  }
  for (const [, state, input, name] of selected) {
    const normal = followUps[fighter + ' ' + state]
    if (normal) {
      assert.equal(input, normal)
      assert.deepEqual([...moves.get(input)], [''], state)
      assert.equal(name, (input.split('~')[1] ?? (input === '2SS' ? '2S' : '5H')) + ' follow-up')
      if (fighter === 'Unika') {
        assert.equal(source[state].category, 'command normal')
        assert.equal(source[state].notation, input.slice(1))
      }
      counts.followUp = (counts.followUp ?? 0) + 1
      continue
    }
    checkDustloop(moves, state, input, name)
    let kind = 'StriveLabs'
    const command = retail[fighter + ' ' + state]
    if (command) {
      assert.equal(input, command, state)
      kind = 'retail'
    } else if (fighter === 'Ragna') {
      const expected = name.replace(/^Air (.+)$/, '$1 (mid-air)')
      assert(labels.includes('{"' + state + '","' + expected + '"}'), state)
    } else {
      const move = source[state]
      assert(move, fighter + ' ' + state)
      let notation = move.notation.replace('spell', '236X').replace('~X~', '~P/K~')
        .replace('[4]6H~P', '[4]6H P').replace('214K~H', '214K H')
      if (state.startsWith('KSMH_')) notation = notation.replace('~', ' ')
      if (fighter === 'Faust' && ['NiceShot', 'Hikimodoshi'].includes(state)) notation = notation.replaceAll('~', ' ')
      assert.equal(input, notation, state)
      if (reviewed[fighter]?.includes(state)) {
        const utility = ['PhysicalLaw', 'Draw_or_Discard', 'Draw_or_Discard_air', 'Hikimodoshi',
          'IrukasanJump', 'USG_Special_04', 'USG_Special_08'].includes(state)
        const superMove = ['UNI_ULT00_MDBuster', 'ABA_ULT2', 'KillMachine_Land'].includes(state)
        assert(move.flags.includes(utility || state === 'Kuebiko' ? 'nonattack' : 'inferred'), state)
        assert.equal(move.category, utility ? 'other' : superMove ? 'super' : 'special', state)
        const expected = move.name.replace(' (from Pull Back)', '').replace(' (2nd)', '')
          .replace('Mr. Dolphin Split', 'Split').replace('Chant (Synthesize)?', 'Chant (Synthesize)')
          .replace('Draw/Discard', state.endsWith('_air') ? 'Air Draw or Discard' : 'Draw or Discard')
        assert.equal(expected, name, state)
        kind = 'observed'
      } else {
        kind = evidence(code, state, move, effects)
      }
    }
    counts[kind] = (counts[kind] ?? 0) + 1
  }
  if (!source) {
    console.log(fighter, selected.length, 'mapped, absent from Lab')
    continue
  }
  const mapped = new Set(selected.map(r => r[1]))
  const groups = {hint: [], additional: [], nonmove: []}
  for (const [state, move] of Object.entries(source)) {
    if (!mapped.has(state)) groups[gapKind(state, move, tentative)].push(state)
  }
  console.log(fighter, selected.length, 'mapped,', ...Object.keys(groups).map(k => groups[k].length + ' ' + k))
  for (const [kind, states] of Object.entries(groups)) {
    totals[kind] += states.length
    if (states.length && process.argv.includes('--gaps')) console.log(' ', kind, ...states)
  }
}
assert.equal(totals.hint, inferred.length)
assert.equal(counts.observed, Object.values(reviewed).flat().length)
assert.equal(counts.retail, Object.keys(retail).length)
assert.equal(counts.followUp, Object.keys(followUps).length)
console.log(rows.length, 'character states', counts)
console.log(totals.hint + totals.additional + totals.nonmove, 'other Lab states', totals)
console.log('Hints are tentative labels. Additional states need review. Nonmove covers execution phases and nonattack utility states. All three are excluded from move counts.')
console.log('Corroborated means an inferred Lab input has a matching move declaration in Strive Plus. Modified scripts alone cannot establish retail behavior.')
console.log('Observed, retail and followUp use manually reviewed retail transitions and inputs with Dustloop command checks. Counts describe state mappings, not hits.')
console.log('This audit checks reference data only. It cannot reproduce gameplay evidence or promote states.')

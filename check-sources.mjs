import {readFile} from 'node:fs/promises'
import {fileURLToPath} from 'node:url'

const root=new URL('./',import.meta.url)
const news='https://www.guiltygear.com/ggst/en/news/post-category/patch/'
const characters='https://raw.githubusercontent.com/nemasu/puddle-farm/master/frontend/src/lib/ladder-characters.ts'
const known = {patch: '2.05', battle: '5.05', notes: 'https://www.guiltygear.com/ggst/en/news/post-5597/'}
const roster = {
  SO: 'Sol', KY: 'Ky', MA: 'May', AX: 'Axl', CH: 'Chipp',
  PO: 'Potemkin', FA: 'Faust', MI: 'Millia', ZA: 'Zato', RA: 'Ramlethal',
  LE: 'Leo', NA: 'Nagoriyuki', GI: 'Giovanna', AN: 'Anji', IN: 'Ino',
  GO: 'Goldlewis', JC: 'Jacko', HA: 'HappyChaos', BA: 'Baiken', TE: 'Testament',
  BI: 'Bridget', SI: 'Sin', BE: 'Bedman?', AS: 'Asuka', JN: 'Johnny',
  EL: 'Elphelt', AB: 'A.B.A', SL: 'Slayer', DI: 'Dizzy', VE: 'Venom',
  UN: 'Unika', LU: 'Lucy', JA: 'Jam', RK: 'Robo-Ky', RG: 'Ragna'
}
const local=path=>readFile(new URL(path,root),'utf8')
async function load(url) {
  const response=await fetch(url,{signal:AbortSignal.timeout(15000)})
  if(!response.ok)throw Error(url+' returned '+response.status)
  return response.text()
}
export function latest(html) {
  const entries=[...html.matchAll(/<a\b[^>]*href="([^"]*\/news\/post-\d+\/)"[^>]*>([\s\S]*?)<\/a>/gi)]
  for(const [,path,title] of entries) {
    const patch=title.match(/\[Ver\.\s*(\d+\.\d+)\]\s*Patch Notes/i)
    const url=new URL(path,news)
    if(patch && url.origin===new URL(news).origin)return {version:patch[1],url:url.href}
  }
  throw Error('No numbered patch notes found. Check the official news layout.')
}
async function checkPatch() {
  const current=latest(await load(news))
  const notes=(await load(current.url)).replace(/<[^>]+>/g,' ').replace(/\s+/g,' ')
  const battle=notes.match(/Battle Version from Ver\.\s*[\d.]+\s+to Ver\.\s*(\d+\.\d+)/i)?.[1]
  console.log('Official patch',current.version,'battle',battle??'unconfirmed',current.url)
  if(known.patch!==current.version || known.battle!==battle || known.notes!==current.url)
    throw Error('Review patch notes and the versions in check-sources.mjs.')
}
async function checkRoster() {
  const names = await rustArray('src/catalog.rs', 'CHARACTERS')
  if (names.join() !== Object.values(roster).join())
    throw Error('Review the character order in src/catalog.rs and check-sources.mjs.')
  const remote=await load(characters)
  const codes=[...remote.matchAll(/^  ([A-Z]{2}): \{\s*en:/gm)].map(m=>m[1]).sort()
  const supported=Object.keys(roster).sort()
  console.log('Roster codes',codes.length,'upstream,',supported.length,'local')
  if(!codes.length || codes.join()!==supported.join())throw Error('Review character codes and catalogue mappings. Upstream codes: '+codes.join(' '))
}
async function rustArray(path,key) {
  const src=await local(path)
  const list=src.split('const '+key+':')[1]?.split('= [')[1]?.split('];')[0]
  if(!list)throw Error('Missing '+key+' in '+path)
  return [...list.matchAll(/"([^"]+)"/g)].map(m=>m[1])
}
function compare(label,expected,current) {
  const missing=expected.filter(x=>!current.includes(x))
  const added=current.filter(x=>!expected.includes(x))
  console.log(label,current.length,'upstream,',expected.length,'local')
  if(missing.length||added.length||!current.length)
    throw Error(label+' changed. Missing ['+missing.join(', ')+'] Added ['+added.join(', ')+']')
}
async function checkPortraits() {
  const page=await load('https://www.guiltygear.com/ggst/en/character/')
  const cards=[...page.matchAll(/<a\s+[^>]*href="(?:https:\/\/www\.guiltygear\.com)?\/ggst\/en\/character\/([\w-]+)\/"[^>]*>([\s\S]*?)<\/a>/g)]
  const keys=cards.filter(([, ,body])=>/src="(?:https:\/\/www\.guiltygear\.com)?\/ggst\/en\/wordpress\/wp-content\/uploads\/[\w./-]+\.jpg"/.test(body)).map(m=>m[1])
  compare('Portraits',await rustArray('src/bin/roundcheck/icons/roster.rs','SLUGS'),keys)
}
async function checkMinis() {
  const kit=await load('https://www.guiltygear.com/ggst/en/fankit/')
  const suffixes=await rustArray('src/bin/roundcheck/icons.rs','SUFFIXES')
  const missing=suffixes.map((s,i)=>String(i+1).padStart(2,'0')+'_chibi_'+s+'.png').filter(name=>!kit.includes('/fankit/'+name))
  if(missing.length)throw Error('Missing mini characters '+missing.join(', '))
  console.log('Mini characters',suffixes.length)
}
async function checkMoves() {
  const data=await load('https://www.dustloop.com/wiki/api.php?action=cargoquery&tables=MoveData_GGST&fields=chara&group_by=chara&limit=100&format=json')
  const names=JSON.parse(data).cargoquery.map(row=>row.title.chara)
  compare('Dustloop move lists',await rustArray('src/bin/roundcheck/moves.rs','ROSTER'),names)
}
if(process.argv[1]===fileURLToPath(import.meta.url)){
  for(const check of [checkPatch,checkRoster,checkPortraits,checkMinis,checkMoves]) {
    try {await check()}catch(err){console.error(err.message,err.cause?.message??'');process.exitCode=1}
  }
}

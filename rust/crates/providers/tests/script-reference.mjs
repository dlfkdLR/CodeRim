// Run the 16 pinned reference readers entirely against the Rust fixtures.
// No provider JS, JavaScript runtime or synthetic transport ships in the app.
import { readFileSync } from 'node:fs'
import vm from 'node:vm'
import assert from 'node:assert/strict'

const fixtureURL = new URL('./fixtures/', import.meta.url)
const repo = new URL('../../../../', import.meta.url)
const read = (base, name) => readFileSync(new URL(name,base),'utf8')
const windows = new URL('Windows/src/CodeRim.Core/Resources/Plugins/',repo)
const mac = new URL('Sources/CodeRim/Resources/ProviderScripts/',repo)
const apple = process.argv.includes('--mac')
const core = new URL('.build/coderim-build/checkouts/CodexBar/Sources/CodexBarCore/Resources/Plugins/',repo)
const primary = apple ? core : windows
const prelude = read(primary,'provider-plugin-prelude.js')
const scripts = read(repo,'Windows/src/CodeRim.Core/Providers/ScriptProviders.cs').match(/Scripts = (\[.+?\]);/)[1]
const ids = JSON.parse(scripts)
assert.equal(new Set(ids).size,16)
const rows = ['tools','platform','accounts'].flatMap(name => JSON.parse(read(fixtureURL,name+'.json')))
const epoch = Date.parse('2026-01-15T12:00:00Z')

function context(id, row) {
    const calls = [...row.calls]
    const extras = []
    const src = read(['poe','xai'].includes(id) ? mac : primary,id+'.js')
    const sandbox = vm.createContext({ epoch })
    vm.runInContext('const NativeDate = Date; Date=class extends NativeDate {constructor(...args){super(...(args.length?args:[epoch]))} static now(){return epoch}}; var provider; function defineProvider(p) { provider=p }',sandbox)
    vm.runInContext(src,sandbox,{timeout:2000})
    const apply = vm.runInContext(prelude,sandbox,{timeout:2000})
    const settings = {
        OPENAI_API_KEY:'fixture-only',
        XAI_TEAM_ID:row.config?.team_id,
        DEEPGRAM_PROJECT_ID:row.config?.project_id,
        SUB2API_BASE_URL:row.config?.endpoint,
        QODER_REGION:row.config?.region,
    }
    for (const field of sandbox.provider.settings || []) {
        if (field.type==='secure' && field.key!=='OPENROUTER_MANAGEMENT_API_KEY') settings[field.key] ??= 'fixture-only'
    }
    const host = {
        http(url,opts,method,json,resolve,reject) {
            try {
                const next=calls.shift()
                if (!next) extras.push(new URL(url).pathname)
                assert(next && url.startsWith(next.url),id+' fixture path mismatch')
                assert.equal(method,next.method || 'GET')
                const bodyText=next.raw ?? JSON.stringify(next.body)
                resolve({status:next.status ?? 200,headers:next.headers||{},bodyText,...json&&{json:JSON.parse(bodyText)}})
            } catch(error) { reject(error) }
        },
        settingGet:k=>settings[k]??null,
        cookieHeader:(_domain,...params)=>params.find(p=>typeof p==='function')('session_id=fixture-only'),
        nextDailyReset:()=>Date.parse('2026-01-16T06:00:00Z'),
        pct:(used,cap)=>cap>0?Math.max(0,used/cap*100):0,
        amountFromPercent:(pct,cap)=>pct*cap/100,
        isDetailLabel:v=>typeof v==='string'&&v.length>0,
        log:()=>{},cacheGet:()=>null,cacheSet:()=>{},
    }
    const ctx=apply({__codexbarNowMillis:epoch,env:{timeZone:'UTC'}},host)
    return {fetch:()=>sandbox.provider.fetchUsage(ctx), calls, extras}
}

// The Rust adapter matrix consumes these exact calls and expected values.
// A script reports a quota, money or an absolute count. The first comparable
// reading and any documented window length must agree under both profiles.
for (const id of ids) {
    const row=rows.find(r=>r.id===(id==='zai'?'glm':id))
    assert(row,id+' requires a Rust fixture')
    const ref=context(id,row)
    const result=await ref.fetch()
    assert.equal(ref.calls.length,0,id+' skipped required input')
    assert.deepEqual(ref.extras,[],id+' made extra requests')
    const expected=row.expected
    const window=result.primary??result.secondary??result.tertiary
    if (expected.percent!==undefined) {
        assert.equal(window.usedPercent,expected.percent,id+' quota')
        if (window.windowMinutes!=null && expected.minutes!=null) assert.equal(window.windowMinutes,expected.minutes,id+' duration')
    } else if (result.cost) {
        assert.equal(result.cost.currency,expected.unit,id+' currency')
        assert.equal(result.cost.used,parseFloat(expected.value),id+' amount')
    } else {
        const first=result.details[0].rows[0]
        assert.equal(parseFloat(first.value),expected.used??parseFloat(expected.value),id+' count')
    }
}
console.log('PASS: 16 bundled '+(apple?'Mac':'Windows')+' provider scripts matched the Rust matrix on the shared synthetic readings')

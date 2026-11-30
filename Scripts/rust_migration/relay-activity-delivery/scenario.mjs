// Product state, SQLite and APNs observations for the already-registered update token.
import { digest } from './src/crypto.mjs';
import { epoch, prepare, fixtureRequest } from './starter-scenario.mjs';

const owner = 'example';
const phone = i => digest('fixture-phone-' + i);
const now = epoch + 30.25;
const activity = (i, fields) => ({
  id: 'a' + i, owner, session: phone(i),
  data: { token: 'synthetic-update-' + i, createdAt: now - 91, sentAt: 0, ...fields },
});
const deadline = n => Number.isFinite(n) ? n - now : String(n);
function snapshot(store, id) { return store.activity(id)?.data ?? null; }
function reset(relay, count, working = true) {
  const { store } = relay;
  for (const table of ['activities','starters','devices','views','sessions','users']) store.run('DELETE FROM ' + table);
  prepare({ store, digest }, Math.max(1, count), 3, false);
  store.run('DELETE FROM starters');
  store.run('DELETE FROM activities');
  if (!working) {
    const device = store.devices(owner, epoch)[0];
    device.snapshot.sessions = [];
    store.saveDevice(owner, device);
  }
  for (let n = 0; n < count; n++) store.saveActivity(activity(n));
  relay.now = () => now;
  if (relay.budget) relay.budget.now = relay.now;
  relay.pushConfigured = true;
  relay.rateLimits?.clear();
  relay.recovery = false;
  relay.schedule = () => {};
}

export async function observations(relay, fetch) {
  const store = relay.store;
  const results = {};
  async function run(label, { row = {}, busy = true, expires = now + 7200, last, result = {status:200},
                              replace, setup, first = false, advance = 0, notice = false, waiting = false } = {}) {
    reset(relay, 1, busy);
    if (notice) relay.notice=()=> 'Synthetic daily budget notice';
    else delete relay.notice;
    if (waiting) {
      const device = store.devices(owner,epoch)[0];
      device.snapshot.sessions[0].phase='waiting';
      store.saveDevice(owner,device);
    }
    let time = now;
    relay.now = () => time;
    if (expires === null) store.run('DELETE FROM sessions WHERE hash=?', phone(0));
    else store.run('UPDATE sessions SET expires=? WHERE hash=?', expires, phone(0));
    store.saveActivity(activity(0,row));
    if (first) { relay.push = async () => ({status:200}); await relay.updateActivity({id:'a0'}); }
    if (last) { const a=store.activity('a0');Object.assign(a.data,last);store.saveActivity(a); }
    if (setup) store.run(setup);
    time += advance;
    let notify, finish;
    const entered = new Promise(resolve => { notify = resolve; });
    const delayed = new Promise(resolve => { finish = resolve; });
    const pushes = [];
    relay.push = async (token, payload, options) => {
      pushes.push({token,payload,options});
      notify();
      if (replace) await delayed;
      if (result === 'throw') throw new Error('simulated APNs transport failure');
      return result;
    };
    const r0 = store.sql.reads, w0=store.sql.writes;
    const pending=relay.updateActivity({id:'a0'});
    if (replace) {
      await entered;
      if (replace === 'delete') store.deleteActivity('a0');
      else {
        const current=store.activity('a0');
        if (replace === 'end') { current.data.ending=true;delete current.data.sentKey; }
        else current.data.token='synthetic-rotated';
        store.saveActivity(current);
      }
      finish();
    }
    let due, error;
    try { due=deadline(await pending); }
    catch (e) { error=e.message; }
    const reads=store.sql.reads-r0,writes=store.sql.writes-w0;
    results[label]={due,error,pushes,reads,writes,row:snapshot(store,'a0')};
    if (setup) store.run('DROP TRIGGER delivery_fault');
  }
  for (const [label,row] of Object.entries({
    expired:{createdAt:now-28800},endLead:{createdAt:now-28440},beforeEndLead:{createdAt:now-28439.9},
    sentEndKey:{ending:true,sentKey:'prior'},endingHeld:{ending:true,sentKey:'prior',lastEnqueuedAt:now-.1},
    retry:{retryAfter:now+1},retryBoundary:{retryAfter:now},routineHeld:{sentAt:now-14.9},
    routineBoundary:{sentAt:now-15},forced:{sentAt:now-1,needsPush:true},
    navigated:{sentAt:now-1,sentRevision:987},sameSecond:{sentAt:0,lastEnqueuedAt:now-.1},
    unexpectedTime:{createdAt:String(now-30),sentAt:String(now-8)},missingCreated:{createdAt:undefined},
    nonnumericIdle:{idleSince:'5'},nullManual:{manualUntil:null},oldQueue:{sentAt:now-.01,lastEnqueuedAt:null},
  })) await run(label,{row});
  for (const [label,row] of Object.entries({idleStarts:{},idleWait:{idleSince:now-119.5},idleEnds:{idleSince:now-120},
      manualWins:{idleSince:now-144,manualUntil:now+1},manualElapsed:{manualUntil:now,idleSince:now-121}}))
    await run(label,{row,busy:false});
  await run('unchanged',{first:true,advance:16});
  await run('busyClearsIdle',{row:{idleSince:now-241}});
  await run('sessionExpired',{expires:now});
  await run('sessionMissing',{expires:null});
  await run('dailyNotice',{notice:true});
  await run('noticeAcknowledged',{notice:true,row:{noticeDay:Math.floor(now/86400)}});
  await run('waitingPriority',{waiting:true});
  await run('waitingAfterNotice',{waiting:true,notice:true,row:{noticeDay:Math.floor(now/86400)}});
  for (const response of [{status:429},{status:503},{status:201},{status:410},{status:400,reason:'BadDeviceToken'},
    {status:400,reason:'DeviceTokenNotForTopic'},{status:400,reason:'Other'},{status:'200'},null,'throw'])
    await run('reply-'+JSON.stringify(response),{result:response});
  for (const replace of ['delete','rotate','end']) {
    for (const result of [{status:200},{status:410},{status:503},'throw']) {
      await run('inflight-'+replace+'-'+JSON.stringify(result),{replace,result});
    }
  }
  await run('failed-ack-write',{setup:`CREATE TRIGGER delivery_fault BEFORE INSERT ON activities
    WHEN json_extract(NEW.data,'$.sentAt')>0 BEGIN SELECT RAISE(FAIL,'fixture acknowledgement failure'); END`});
  await run('failed-delete',{row:{ending:true},setup:`CREATE TRIGGER delivery_fault BEFORE DELETE ON activities
    BEGIN SELECT RAISE(FAIL,'fixture deletion failure'); END`});
  // Exercise real authenticated request handling and later/alarm lifetime, including a first failed delivery.
  reset(relay,0);
  let clock=now, reject=true;
  relay.now=() => clock;
  if (relay.budget) relay.budget.now=relay.now;
  const pushes=[],alarms=[],responses=[];
  relay.schedule=at=>alarms.push(deadline(at));
  relay.push=async (token,payload,options)=>{
    pushes.push({token,payload,options});
    if (reject) {reject=false;return {status:503};}
    return {status:200};
  };
  for (const [method,path,body] of [
    ['POST','/v1/activities',{activityID:'normal',pushToken:'a'.repeat(64)}],
    ['POST','/v1/activities',{activityID:'bad',pushToken:'xyz'}],
    ['DELETE','/v1/activities',{}],
  ]) {
    const response=await fetch(fixtureRequest(method,path,body,'fixture-phone-0'));
    responses.push([response.status,await response.json()]);
    await relay.pending;
    clock+=61;
    await relay.alarm();
  }
  const routes={responses,pushes,alarms,remaining:store.activities(owner)};
  // The slow phone has an in-flight update. A different phone must deliver
  // before release, while the same owner's queued next pass observes token rotation.
  reset(relay,2);
  const order=[];
  let ready,fast,release;
  const slowStarted=new Promise(resolve=>{ready=resolve;});
  const fastSent=new Promise(resolve=>{fast=resolve;});
  const wait=new Promise(resolve=>{release=resolve;});
  relay.push=async (token,payload)=>{
    order.push(['start',token,payload.aps.event]);
    if (token==='synthetic-update-0') {ready();await wait;}
    if (token==='synthetic-update-1') fast();
    order.push(['finish',token]); return {status:200};
  };
  const inFlight=relay.tick(owner);
  await Promise.all([slowStarted,fastSent]);
  const queued=relay.tick(owner);
  const rotating=store.activity('a0');
  rotating.data.token='synthetic-rotated';
  store.saveActivity(rotating);
  relay.now=()=>now+2;
  release();
  await Promise.all([inFlight,queued]);
  return {cases:results, routes, overlapping:{order,rows:store.activities(owner)}};
}

export function profileSeed(relay, mode) {
  reset(relay, mode === 'empty' || mode === 'idle' ? 0 : 8);
  relay.profileMode=mode;
  relay.profileTime=now;
  relay.now=()=>relay.profileTime;
  if(relay.budget)relay.budget.now=relay.now;
  relay.push=async()=>({status:mode === 'retry' ? 503 : 200});
}
export async function profilePass(relay, fetch) {
  if (relay.profileMode === 'http-register') {
    relay.profileTime+=16;
    const r=relay.store.sql.reads,w=relay.store.sql.writes;
    const response=await fetch(fixtureRequest('POST','/v1/activities',
      {activityID:'profile',pushToken:'b'.repeat(64)},'fixture-phone-0'));
    await relay.pending;
    await response.text();
    return [relay.store.sql.reads-r,relay.store.sql.writes-w,response.status];
  }
  if (relay.profileMode === 'end') {
    for (let index=0;index<8;index++) relay.store.saveActivity(activity(index,{ending:true,sentKey:'local'}));
  }
  if (relay.profileMode === 'send' || relay.profileMode === 'retry') {
    for (const row of relay.store.activities(owner)) {
      row.data.needsPush=true;
      relay.store.saveActivity(row);
    }
  }
  relay.profileTime+=relay.profileMode==='retry'?61:16;
  const r=relay.store.sql.reads,w=relay.store.sql.writes;
  await relay.pass(owner);
  return [relay.store.sql.reads-r,relay.store.sql.writes-w];
}

export async function recovery(relay, seed) {
  if (seed) {
    reset(relay,1);relay.push=async()=>({status:429});
    return {due:deadline(await relay.updateActivity({id:'a0'})),row:snapshot(relay.store,'a0')};
  }
  let time=now+59.75;
  const events=[];
  relay.now=()=>time;
  if(relay.budget)relay.budget.now=relay.now;
  relay.push=async(token,payload,options)=>{events.push({token,payload,options});return {status:200};};
  const blocked=deadline(await relay.updateActivity({id:'a0'}));
  time=now+60;
  const after=deadline(await relay.updateActivity({id:'a0'}));
  return {blocked,after,events,row:snapshot(relay.store,'a0')};
}

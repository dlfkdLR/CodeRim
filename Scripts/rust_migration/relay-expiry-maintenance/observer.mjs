import {execFileSync} from 'node:child_process';

export const readProcess = (observer, pid) => JSON.parse(execFileSync(observer,[pid],{encoding:'utf8'}));
export function processes() {
  const ps = execFileSync('ps',['-Ao','pid=,ppid=,comm='],{encoding:'utf8'});
  const owned = ps.trim().split('\n').map(line => line.trim().split(/\s+/));
  return new Set(owned.filter(([,parent,...path]) => Number(parent) === process.pid && path.join(' ').endsWith('/workerd')).map(([pid]) => pid));
}

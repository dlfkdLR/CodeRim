import {RelayObject} from 'ENTRY';
export {default} from 'ENTRY';
import {sanitizeSnapshot} from './src/model.mjs';

export class Fixture extends RelayObject {
  async fetch(request) {
    const path=new URL(request.url).pathname;
    if(path==='/_ready')return Response.json(true);
    if(path!=='/_normalize')return super.fetch(request);
    const {body,count}=await request.json();
    let total=0;
    for(let i=0;i<count;i++){
      const report=sanitizeSnapshot(body,body.generatedAt,this.relay.snapshotSanitizer);
      total+=report.providers.length+report.sessions.length+report.providers[0].name.length;
    }
    return Response.json(total);
  }
}

const epoch=1804000000;
export function snapshot(count,complex=false){
 const providers=Array.from({length:count},(_,i)=>({
   id:'demo-'+i,name:complex?'조각 A🧭 '+i:'Desk '+i,state:i%4?'ready':'partial',
   windows:[{name:complex?'일간 "한도"':'Daily',remainingPercent:i%2?55.2:null,resetsAt:epoch+7200+i},{name:'Week',remainingPercent:97.345,resetsAt:i%3?epoch+9000:null}],
   todayTokens:i+13000,localState:'ready',updatedAt:epoch-i-0.125,
 }));
 const sessions=Array.from({length:Math.min(count,64)},(_,i)=>({providerID:'demo-'+i,phase:i%3?'working':'waiting',title:complex?'야간 🧭 '+i:'Work '+i,since:epoch-87-i}));
 return {schemaVersion:1,generatedAt:epoch,providers,sessions};
}

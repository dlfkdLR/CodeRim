// Serialize the read/compare/write on the one Durable Object alarm.
export function alarmScheduler(storage, { now = () => Date.now(), onSet = () => {} } = {}) {
  let previous = Promise.resolve();
  return due => {
    const decision = previous.then(async () => {
      const current = await storage.getAlarm();
      const next = Math.max(now() + 1000, due * 1000);
      if (current == null || next < current) {
        await storage.setAlarm(next);
        onSet();
      }
    });
    previous = decision.catch(() => {});
    return decision;
  };
}

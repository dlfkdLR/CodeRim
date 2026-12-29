export function durableSQL(storage) {
  return {
    writes: 0,
    reads: 0,
    all(query, ...params) {
      const cursor = storage.sql.exec(query, ...params);
      const rows = cursor.toArray();
      this.reads += cursor.rowsRead ?? rows.length;
      return rows;
    },
    run(query, ...params) {
      const cursor = storage.sql.exec(query, ...params);
      cursor.toArray();
      this.writes += Math.max(1, cursor.rowsWritten ?? 1);
      this.reads += cursor.rowsRead ?? 0;
    },
    exec(query) { storage.sql.exec(query); },
    transaction(body) { return storage.transactionSync(body); },
  };
}

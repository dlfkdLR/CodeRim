"""Compare Windows dashboard session links, orphan diagnostics and attachment list identity."""
from contextlib import closing
import hashlib
import sqlite3
import statistics


def compare_stored_sessions(work, run):
    results = {}
    providers = ['codex', 'claude', 'empty', 'null-id', 'bad-time', 'bad-orphan', 'null-count', 'count-overflow']
    for encoding in ('UTF-8', 'UTF-16le', 'UTF-16be'):
        for version in (2, 97):
            database = work / f'session-{encoding}-{version}.db'
            with closing(sqlite3.connect(database)) as connection, connection:
                connection.execute(f"PRAGMA encoding='{encoding}'")
                connection.execute('CREATE TABLE session_links(provider,id,parentId)')
                connection.execute('CREATE TABLE session_metadata(provider,id,started,project,projectTime)')
                connection.execute('CREATE TABLE attachments(provider,id,session,time,count)')
                connection.execute(f'PRAGMA user_version={version}')
                for provider in providers[:2]:
                    values = ['A'*64, b'A'*64, '\u4141'*32, 'a'*64, 'A'*64+'\0suffix', '', 'é', 'e\u0301', '기록', 42, b'\xff']
                    for index, key in enumerate(values):
                        connection.executemany('INSERT INTO session_links VALUES (?,?,?)', [(provider, key, None)]*2)
                        connection.execute('INSERT INTO session_metadata VALUES (?,?,?,?,?)',
                                           (provider, key, -62135596800000, 'project', 253402300799999))
                        if index % 4 != 2:
                            connection.execute('INSERT INTO attachments VALUES (?,?,?,?,?)',
                                               (provider, str(index), key, -1, 2147483647))
                connection.execute("INSERT INTO session_links VALUES ('null-id',NULL,NULL)")
                connection.execute("INSERT INTO session_links VALUES ('bad-time','link',NULL)")
                connection.execute("INSERT INTO session_metadata VALUES ('bad-time','link',253402300800000,NULL,NULL)")
                connection.execute("INSERT INTO attachments VALUES ('bad-orphan','a','unknown',-62135596800001,1)")
                connection.execute("INSERT INTO attachments VALUES ('null-count','a','unknown',0,NULL)")
                connection.execute("INSERT INTO attachments VALUES ('count-overflow','a','unknown',0,2147483648)")
            sides = ['public', 'candidate', 'public']
            states = [run(side, 'stored-sessions', work, database, *providers) for side in sides]
            assert states[0] == states[1] == states[2]
            assert all(row['count'] == 22 and row['images'] > 0 and row['mutable'] for row in states[0][:2])
            assert all(set(row['aliases']) == {True, False} for row in states[0][:2])
            assert [row['error'] for row in states[0][3:]] == [
                'InvalidOperationException', 'ArgumentOutOfRangeException', 'ArgumentOutOfRangeException',
                'InvalidOperationException', 'OverflowException']
            with closing(sqlite3.connect(database)) as connection:
                assert connection.execute('PRAGMA integrity_check').fetchone() == ('ok',)
                assert connection.execute('PRAGMA user_version').fetchone() == (version,)
            results[f'{encoding}-{version}'] = states[0]

    database = work / 'populated-sessions.db'
    run('public', 'stored-sessions', work, database, 'empty')
    keys = [hashlib.sha256(str(i).encode('ascii')).hexdigest().upper() for i in range(500)]
    with closing(sqlite3.connect(database)) as connection, connection:
        for provider in ('links', 'images'):
            connection.executemany('INSERT INTO session_links VALUES (?,?,?)',
                                   [(provider, key, None) for key in keys])
        connection.executemany('INSERT INTO attachments VALUES (?,?,?,?,?)',
                               [('images', f'{i}-{j}', key, i + j, 1) for i, key in enumerate(keys) for j in range(8)])
    costs = {'public': [], 'candidate': []}
    for order in [('public', 'candidate'), ('candidate', 'public')]:
        for side in order:
            samples = run(side, 'stored-session-cost', work, database, 'links', 'images')
            assert all(row['links'] == 500 and row['images'] == (4000 if row['provider'] == 'images' else 0) for row in samples)
            costs[side].extend(samples)
    results['medianPerRead'] = {side: {provider: {key: statistics.median(row[key] for row in samples
        if row['provider'] == provider) for key in ('elapsed', 'allocated', 'cpuUs')} for provider in ('links', 'images')}
        for side, samples in costs.items()}
    return results

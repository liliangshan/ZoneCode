#!/usr/bin/python3 -I
"""A disposable stdio service with scripted faults. No files, network or real credentials."""
import json
import os
import signal
import subprocess
import sys
import time

mode = sys.argv[1] if len(sys.argv) > 1 else ''
seen = []
PROBES = {'mysql': 'sql_query', 'mssql': 'db_sql_query', 'ssh': 'ssh_test_connection', 'redis': 'test_connection',
          'redis-silent': 'test_connection'}
if len(sys.argv) > 2:
    with open(sys.argv[2], 'a') as starts:
        starts.write(str(os.getpid()) + '\n')


def send(frame):
    sys.stdout.write(json.dumps(frame) + '\n')
    sys.stdout.flush()


def reply(request, result):
    send({'jsonrpc': '2.0', 'id': request['id'], 'result': result})


if mode in ('term', 'stubborn'):
    def stop(*_):
        if mode == 'term':
            os._exit(0)
    signal.signal(signal.SIGTERM, stop)
if mode == 'stubborn':
    # A helper in the same process group, like the server behind an npx wrapper.
    subprocess.Popen([sys.executable, '-I', '-c', 'import signal,time\nsignal.signal(signal.SIGTERM,signal.SIG_IGN)\ntime.sleep(60)'],
                     stdin=subprocess.DEVNULL)
if mode == 'deaf':
    time.sleep(60)
if mode == 'calls':
    # Files in the workspace choose the fault, so one saved configuration covers every case.
    # Slow until the file is removed.
    patience = time.time() + 60
    while os.path.exists('slow') and time.time() < patience:
        time.sleep(0.02)
    if os.path.exists('broken'):
        sys.exit('cannot start with ' + os.environ.get('DB_PASSWORD', ''))
if mode == 'chatty':
    print('starting up, not JSON')
    print('\x1b[31mwarning\x1b[0m password=' + os.environ['DB_PASSWORD'], flush=True)
    sys.stderr.write('connecting with ' + os.environ['DB_PASSWORD'] + ' to port ' + os.environ['DB_PORT'] + '\n')
    sys.stderr.flush()
    send({'jsonrpc': '2.0', 'id': 'ping-1', 'method': 'ping'})
    send({'jsonrpc': '2.0', 'id': 7, 'method': 'roots/list'})
    send({'jsonrpc': '2.0', 'method': 'notifications/tools/list_changed'})

held = None
for line in sys.stdin:
    frame = json.loads(line)
    seen.append(frame)
    method = frame.get('method')
    if method == 'ping':
        if not os.path.exists('mute'):
            reply(frame, {})
    elif method == 'hold':
        held = frame
    elif method == 'release':
        reply(frame, 'second')
        reply(held, 'first')
    elif method == 'batch':
        sys.stdout.write(json.dumps([{'jsonrpc': '2.0', 'method': 'notifications/message'},
                                     {'jsonrpc': '2.0', 'id': frame['id'], 'result': 'batched'}]) + '\n')
        sys.stdout.flush()
    elif method == 'initialize' and mode == 'modern':
        send({'jsonrpc': '2.0', 'id': frame['id'], 'error': {'code': -32022, 'message': 'use 2026-07-28'}})
    elif method == 'initialize':
        reply(frame, {'protocolVersion': '2025-03-26', 'capabilities': {'tools': {}},
                      'serverInfo': {'name': 'fixture', 'version': '1'}})
    elif method == 'tools/list' and mode in PROBES:
        if mode == 'redis-silent':
            continue
        name = PROBES[mode]
        reply(frame, {'tools': [{'name': name, 'inputSchema': {'type': 'object'}}]})
    elif method == 'tools/call' and mode in PROBES:
        # Each package reports an unreachable server in its own way.
        ok = os.environ.get('REACHABLE') == 'true'
        if mode == 'mysql':
            assert frame['params'] == {'name': 'sql_query', 'arguments': {'sql': 'SELECT 1'}}
        if mode == 'redis':
            reply(frame, {'content': [{'type': 'text', 'text': json.dumps({'connected': ok, 'error': 'refused'})}]})
        elif ok:
            reply(frame, {'content': [{'type': 'text', 'text': '[]'}]})
        elif mode == 'ssh':
            reply(frame, {'content': [{'type': 'text', 'text': 'bad login ' + os.environ['SSH_PASSWORD']}], 'isError': True})
        else:
            send({'jsonrpc': '2.0', 'id': frame['id'], 'error': {'code': -32603, 'message': 'access denied'}})
    elif method == 'tools/list' and mode == 'calls':
        kind = 'string' if os.path.exists('changed') else 'integer'
        reply(frame, {'tools': [{'name': name, 'inputSchema': {'type': 'object', 'properties': {'id': {'type': kind}}}}
                                for name in ('read', 'write', 'crash', 'refuse', 'hold')]})
    elif method == 'tools/list' and 'cursor' not in frame['params']:
        reply(frame, {'tools': [{'name': 'read', 'annotations': {'readOnlyHint': True},
                                 'inputSchema': {'type': 'object'}}], 'nextCursor': 'two'})
    elif method == 'tools/list':
        reply(frame, {'tools': [{'name': 'write', 'inputSchema': {'type': 'object'}}] +
                      [{'name': 'twice', 'inputSchema': {'type': 'object'}}] * 2 +
                      [{'name': 'broken', 'inputSchema': {'type': 'object', 'required': 'id'}}]})
    elif method == 'tools/call':
        name, arguments = frame['params']['name'], frame['params']['arguments']
        if len(sys.argv) > 2:
            with open(sys.argv[2] + '.calls', 'a') as calls:
                calls.write(json.dumps([name, arguments]) + '\n')
        if name == 'hold':
            continue
        # Far more than a pipe holds: the call hangs unless the error output is read too.
        sys.stderr.write('log line\n' * 40000)
        sys.stderr.flush()
        if name == 'crash':
            os._exit(3)
        if name == 'refuse':
            send({'jsonrpc': '2.0', 'id': frame['id'], 'error': {'code': -32602, 'message': 'unknown table'}})
        else:
            reply(frame, {'content': [{'type': 'text', 'text': 'got ' + json.dumps(arguments)}], 'isError': name == 'write'})
    elif method == 'seen':
        reply(frame, seen)
    elif method == 'fail':
        send({'jsonrpc': '2.0', 'id': frame['id'], 'error': {'code': -32602, 'message': 'missing table'}})
    elif method == 'odd':
        send({'jsonrpc': '2.0', 'id': frame['id']})
    elif method == 'exit':
        sys.exit(9)
    elif method == 'oversize':
        sys.stdout.write('x' * (5 * 1024 * 1024))
        sys.stdout.flush()
    elif method == 'flood':
        note = json.dumps({'jsonrpc': '2.0', 'method': 'notifications/message', 'params': 'n' * 100000}) + '\n'
        while True:
            sys.stdout.write(note)

if mode in ('term', 'stubborn'):
    time.sleep(60)

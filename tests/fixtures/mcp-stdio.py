#!/usr/bin/python3 -I
"""Read a fixed, disposable dataset over line-delimited stdio. No Node, filesystem tools or network."""
import json
import os
import shutil
import sys
import time


def respond(request):
    """Expose a read, a non-callable write and a few explicit fault cases for the native harness."""
    method = request['method']
    if method == 'initialize':
        return {'protocolVersion': request['params']['protocolVersion'], 'capabilities': {'tools': {}},
                'serverInfo': {'name': 'isolated-stdio', 'version': '1'}}
    if method == 'tools/list':
        return {'tools': [
            {'name': 'read_note', 'description': 'Read the fixture note', 'annotations': {'readOnlyHint': True},
             'inputSchema': {'type': 'object', 'properties': {'key': {'type': 'string'}}, 'required': ['key'], 'additionalProperties': False}},
            {'name': 'write_note', 'annotations': {'readOnlyHint': False}, 'inputSchema': {'type': 'object'}},
            {'name': 'unmarked', 'inputSchema': {'type': 'object'}}]}
    assert method == 'tools/call' and request['params']['name'] == 'read_note'
    key = request['params']['arguments']['key']
    if key == 'pid':
        return {'content': [{'type': 'text', 'text': str(os.getpid())}]}
    if key == 'exit':
        sys.exit(9)
    if key == 'hold':
        time.sleep(45)
    if key == 'error':
        return {'isError': True, 'content': [{'type': 'text', 'text': 'private diagnostic'}]}
    assert key == 'site' and not shutil.which('node')
    assert not any(k in os.environ for k in ['ANTHROPIC_API_KEY', 'NODE_OPTIONS', 'OPENAI_API_KEY'])
    return {'content': [{'type': 'text', 'text': 'stdio: River walks'}]}


for line in sys.stdin:
    frame = json.loads(line)
    if frame['method'] == 'notifications/initialized':
        assert 'id' not in frame
        continue
    result = respond(frame)
    print(json.dumps({'jsonrpc': '2.0', 'id': frame['id'], 'result': result}), flush=True)

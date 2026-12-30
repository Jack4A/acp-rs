#!/usr/bin/env python3
"""Offline stream-json contract peer."""
import sys, json, os
assert '--acp' not in sys.argv
assert sys.argv[sys.argv.index('--permission-mode')+1]=='default'
assert sys.argv[sys.argv.index('--max-model-request-retries')+1]=='0'
cwd = sys.argv[sys.argv.index('--cwd')+1]
def emit(**data):
    print(json.dumps(dict(session_id='native-1',**data)),flush=True)
for line in sys.stdin:
    data=json.loads(line)
    if data['type']=='control_request':
        if data['request']['subtype']=='initialize':
            emit(type='system',subtype='init',cwd=cwd)
            if os.getenv('FIXTURE_REQUIRE_AUTH'):
                emit(type='assistant',error='authentication_failed')
                sys.exit(1)
            emit(type='control_response',response={'request_id':data['request_id'],'subtype':'success'})
        else:
            emit(type='result',subtype='cancelled')
    elif data['type']=='user':
        with open(os.path.join(cwd,'calls'),'a') as out: out.write(str(os.getpid())+'\n')
        text=data['message']['content'][0]['text']
        if text=='permission':
            emit(type='control_request',request_id='p',request={'subtype':'can_use_tool','tool_name':'edit','tool_use_id':'t','input':{}})
        elif text=='wait':
            emit(type='assistant',message={'content':[{'type':'text','text':'waiting'}]})
        else:
            emit(type='result',result=text)
    elif data['type']=='control_response':
        emit(type='result',result=data['response']['response']['behavior'])

"""Local KAP contract peer, using only disposable data."""
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

cwd = sys.argv[1]
def item(sid):
    row = dict(id=sid,cwd='/' if sid=='other' else cwd,activity='turn' if sid=='busy' else 'idle',
               title='Test',pending_interaction='question' if sid=='question' else 'none')
    if sid not in ('legacy', 'unverified', 'question'):
        row['session_access'] = {'writable':sid!='readonly'}
    return row

class Handler(BaseHTTPRequestHandler):
    def log_message(self,*args): pass
    def respond(self,data,raw=False):
        body=json.dumps(data if raw else dict(code=0,data=data)).encode()
        self.send_response(200)
        self.send_header('Content-Length',str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if self.path=='/openapi.json':
            return self.respond({
                'info':{'title':'Kimi Code Server API','version':self.server.version},
                'components':{'schemas':{'Session':{'properties':{'activity':{},'pending_interaction':{}}}}},
                'paths':{'/api/v1/sessions/{session_id}/prompts':{'post':{}}},
            },raw=True)
        if self.path.startswith('/api/v1/sessions?'):
            if 'fields=' in self.path:
                return self.send_error(400, "Unsupported projection")
            return self.respond({'items':[item('existing'),item('other')]})
        if '/agents/main/turns?' in self.path:
            turn=dict(status='ended',outcome='completed',prompt_ids=[self.server.prompt_id],
                      items=[dict(type='assistant_message',text='fixture answer')])
            if '/legacy/' in self.path:
                turn['items'].insert(0,dict(type='user_message',prompt_ids=turn.pop('prompt_ids')))
                if self.server.mixed:
                    turn['prompt_ids']=['another-prompt']
            return self.respond({'turns':[turn]})
        sid=self.path.split('/')[-1]
        self.server.version='2.12.0' if sid=='unverified' else '2.11.1'
        self.respond(item(sid))
    def do_POST(self):
        body=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        if self.path=='/api/v1/sessions':
            assert body['cwd']==cwd
            self.respond(item('new'))
        elif self.path.endswith(('/existing/prompts','/legacy/prompts')):
            self.server.prompt_id=body['prompt_id']
            self.server.mixed=body['content'][0]['text']=='mixed'
            self.respond({'prompt_id':self.server.prompt_id})
        elif self.path.endswith(('/existing:wait','/legacy:wait')):
            self.respond({'session':item(self.path.split('/')[-1][:-5]),'timed_out':False})
        else: self.send_error(403)
server=HTTPServer(('127.0.0.1',0),Handler)
print(server.server_port,flush=True)
server.serve_forever()

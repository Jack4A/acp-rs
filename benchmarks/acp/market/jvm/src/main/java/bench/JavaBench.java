package bench;
import com.agentclientprotocol.sdk.client.*;
import com.agentclientprotocol.sdk.client.transport.*;
import com.agentclientprotocol.sdk.spec.AcpSchema.*;
import reactor.core.publisher.*;
import java.util.*;
import java.util.concurrent.*;

public final class JavaBench {
 public static void main(String[] args)throws Exception{
  int rounds=Integer.parseInt(args[0]),chunks=Integer.parseInt(args[1]),count=Integer.parseInt(args[2]);
  String cwd=System.getenv("BENCH_CWD");
  double init=Metrics.now();ConcurrentHashMap<String,Metrics.Sample> current=new ConcurrentHashMap<>();
  AcpAsyncClient client=AcpClient.async(new StdioAcpClientTransport(AgentParameters.builder(args[3]).build()))
    .sessionUpdateHandler(n->Mono.fromRunnable(()->{
     if(n.update() instanceof AgentMessageChunk chunk && chunk.content() instanceof TextContent text){
      Metrics.Sample s=current.get(n.sessionId());if(s==null)throw new AssertionError("Unrouted update");s.observe(text.text());
     }
    })).build();
  try {
   client.initialize().block();List<String> sessions=new ArrayList<>();
   for(int i=0;i<count;i++)sessions.add(client.newSession(new NewSessionRequest(cwd,List.of())).block().sessionId());
   double initialized=Metrics.now()-init;double started=Metrics.now(),cpu=Metrics.cpu();
   List<Map<String,Object>> rows=Flux.range(0,count).flatMap(index->{String id=sessions.get(index);
    return Flux.range(0,rounds).concatMap(round->Mono.defer(()->{
     Metrics.Sample s=new Metrics.Sample();current.put(id,s);
     return client.prompt(new PromptRequest(id,List.of(new TextContent(Integer.toString(chunks)))))
       .map(response->{if(!response.stopReason().toString().equalsIgnoreCase("END_TURN"))throw new AssertionError(response.stopReason());return s.finish(index,round,chunks);});
    }));
   },count).collectList().block();
   Metrics.print("java-"+System.getProperty("bench.json","jackson2"),rounds,chunks,count,initialized,started,cpu,rows);
  } finally {client.closeGracefully().block();}
 }
}

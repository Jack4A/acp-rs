package bench
import com.agentclientprotocol.client.Client
import com.agentclientprotocol.client.ClientInfo
import com.agentclientprotocol.common.ClientSessionOperations
import com.agentclientprotocol.common.Event
import com.agentclientprotocol.common.SessionCreationParameters
import com.agentclientprotocol.model.*
import com.agentclientprotocol.protocol.Protocol
import com.agentclientprotocol.transport.StdioTransport
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.flow.flow

fun main(args:Array<String>) = runBlocking {
 val rounds=args[0].toInt();val chunks=args[1].toInt();val count=args[2].toInt()
 val init=Metrics.now()
 val process=ProcessBuilder(args[3]).redirectError(ProcessBuilder.Redirect.DISCARD).start()
 val reader=process.inputStream.bufferedReader();val writer=process.outputStream.bufferedWriter()
 val lines=flow {while(true){val line=reader.readLine()?:break;emit(line)}}
 val transport=StdioTransport(parentScope=this,ioDispatcher=Dispatchers.IO,input=lines,output={line->writer.write(line);writer.newLine();writer.flush()})
 val protocol=Protocol(this,transport);val client=Client(protocol)
 try {
  protocol.start();client.initialize(ClientInfo(capabilities=ClientCapabilities()))
  val sessions=(0 until count).map {client.newSession(SessionCreationParameters(System.getenv("BENCH_CWD"),emptyList())) {_,_->object:ClientSessionOperations {
   override suspend fun requestPermissions(toolCall:SessionUpdate.ToolCallUpdate,permissions:List<PermissionOption>,_meta:kotlinx.serialization.json.JsonElement?)=RequestPermissionResponse(RequestPermissionOutcome.Cancelled)
   override suspend fun notify(notification:SessionUpdate,_meta:kotlinx.serialization.json.JsonElement?) {}
  }}}
  val initialized=Metrics.now()-init;val started=Metrics.now();val cpu=Metrics.cpu()
  val rows=coroutineScope {sessions.mapIndexed {index,session->async {
   (0 until rounds).map {round->
    val sample=Metrics.Sample()
    session.prompt(listOf(ContentBlock.Text(chunks.toString()))).collect {event->when(event){
     is Event.SessionUpdateEvent->{val update=event.update;if(update is SessionUpdate.AgentMessageChunk){val text=update.content;if(text is ContentBlock.Text)sample.observe(text.text)}}
     is Event.PromptResponseEvent->check(event.response.stopReason==StopReason.END_TURN)
    }}
    sample.finish(index,round,chunks)
   }
  }}.awaitAll().flatten()}
  Metrics.print("kotlin",rounds,chunks,count,initialized,started,cpu,rows)
 } finally {
  protocol.close();process.outputStream.close();if(!process.waitFor(3,java.util.concurrent.TimeUnit.SECONDS))process.destroyForcibly()
 }
}

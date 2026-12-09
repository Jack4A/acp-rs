import ACP
import ACPModel
import Foundation

@main struct Main {
 static func main() async throws {
  let args=CommandLine.arguments;let rounds=Int(args[1])!,chunks=Int(args[2])!,count=Int(args[3])!
  let initTime=now();let client=Client();let samples=Samples()
  let notifications=await client.notifications
  let reader=Task {
   let encoder=JSONEncoder(),decoder=JSONDecoder()
   for await n in notifications {
    guard n.method=="session/update",let params=n.params else {continue}
    let update=try decoder.decode(SessionUpdateNotification.self,from:encoder.encode(params))
    if case .agentMessageChunk(let content)=update.update,case .text(let text)=content {samples.observe(update.sessionId.value,text.text)}
   }
  }
  do {
   try await client.launch(agentPath:args[4],workingDirectory:ProcessInfo.processInfo.environment["BENCH_CWD"])
   _=try await client.initialize(capabilities:ClientCapabilities())
   var sessions:[SessionId]=[];for _ in 0..<count {sessions.append(try await client.newSession(workingDirectory:ProcessInfo.processInfo.environment["BENCH_CWD"]!).sessionId)}
   let initialized=now()-initTime,started=now(),cpuStart=cpu()
   // Task-group result values are Sendable; JSON object materialization stays on the caller.
   struct Batch: @unchecked Sendable {let rows:[[String:Any]]}
   let batches=try await withThrowingTaskGroup(of:Batch.self) {group in
    for (index,id) in sessions.enumerated(){group.addTask {
     var rows:[[String:Any]]=[]
     for round in 0..<rounds {let s=Sample(chunks);samples.put(id.value,s);let response=try await client.sendPrompt(sessionId:id,content:[.text(TextContent(text:String(chunks)))]);precondition(response.stopReason == .endTurn);await s.wait();rows.append(s.finish(index,round))}
     return Batch(rows:rows)
    }}
    var result:[Batch]=[];for try await batch in group{result.append(batch)};return result
   }
   try report("swift-wiedymi",rounds,chunks,count,initialized,started,cpuStart,batches.flatMap{$0.rows})
  } catch {await client.terminate();reader.cancel();throw error}
  await client.terminate();reader.cancel()
 }
}

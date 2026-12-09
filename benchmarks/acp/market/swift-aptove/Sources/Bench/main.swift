import ACP
import ACPModel
import Foundation
struct BenchClient: Client {
 let samples:Samples
 var capabilities:ClientCapabilities{ClientCapabilities()}
 func onSessionUpdate(_ update:SessionUpdate) async {
  if case .agentMessageChunk(let chunk)=update,case .text(let text)=chunk.content {samples.observe("active",text.text)}
 }
}
@main struct Main {
 static func main() async throws {
  let args=CommandLine.arguments;let rounds=Int(args[1])!,chunks=Int(args[2])!,count=Int(args[3])!
  let initTime=now();let process=Process();process.executableURL=URL(fileURLWithPath:args[4]);let input=Pipe(),output=Pipe();process.standardInput=input;process.standardOutput=output;process.standardError=FileHandle.nullDevice;try process.run()
  let transport=StdioTransport(input:output.fileHandleForReading,output:input.fileHandleForWriting)
  let samples=Samples();let connection=ClientConnection(transport:transport,client:BenchClient(samples:samples))
  defer{try? input.fileHandleForWriting.close();if process.isRunning{process.terminate()}}
  _=try await connection.connect()
  // Reachability probe first: current public callback omits session IDs, so only
  // a single-session run can be routed without bypassing the SDK's client API.
  precondition(count==1,"Public Client callback does not expose session ID")
  let session=try await connection.createSession(request:NewSessionRequest(cwd:ProcessInfo.processInfo.environment["BENCH_CWD"]!))
  let initialized=now()-initTime,started=now(),cpuStart=cpu();var rows:[[String:Any]]=[]
  for round in 0..<rounds {
   let s=Sample(chunks);samples.put("active",s)
   _=try await connection.prompt(request:PromptRequest(sessionId:session.sessionId,prompt:[.text(TextContent(text:String(chunks)))]))
   await s.wait();rows.append(s.finish(0,round))
  }
  try report("swift-aptove",rounds,chunks,count,initialized,started,cpuStart,rows);await connection.disconnect()
 }
}

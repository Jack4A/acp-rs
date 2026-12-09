import Foundation
import Darwin
func now() -> Double { Double(DispatchTime.now().uptimeNanoseconds)/1e6 }
func cpu() -> Double { var r = rusage(); getrusage(RUSAGE_SELF,&r); return Double(r.ru_utime.tv_sec+r.ru_stime.tv_sec)*1000 + Double(r.ru_utime.tv_usec+r.ru_stime.tv_usec)/1000 }
final class Sample: @unchecked Sendable {
 let start=now(); let expected:Int; let lock=NSLock(); var first:Double?; var events=0;var bytes=0;var waiter:CheckedContinuation<Void,Never>?
 init(_ expected:Int){self.expected=expected}
 func observe(_ text:String){if text.isEmpty{return};lock.lock();if first==nil{first=now()-start};events+=1;bytes+=text.utf8.count;precondition(events<=expected);let w=events==expected ? waiter:nil;if events==expected{waiter=nil};lock.unlock();w?.resume()}
 func register(_ w:CheckedContinuation<Void,Never>){lock.lock();let done=events==expected;if !done{waiter=w};lock.unlock();if done{w.resume()}}
 func wait() async {await withCheckedContinuation {register($0)}}
 func finish(_ index:Int,_ round:Int)->[String:Any]{lock.lock();defer{lock.unlock()};precondition(events==expected && bytes==expected*64 && first != nil);return ["session":index,"round":round,"elapsed_ms":now()-start,"first_text_ms":first!,"events":events,"bytes":bytes,"passed":true]}
}
final class Samples: @unchecked Sendable {
 let lock=NSLock();var samples:[String:Sample]=[:]
 func put(_ id:String,_ s:Sample){lock.lock();samples[id]=s;lock.unlock()}
 func observe(_ id:String,_ text:String){lock.lock();let s=samples[id];lock.unlock();precondition(s != nil);s!.observe(text)}
}
func report(_ client:String,_ rounds:Int,_ chunks:Int,_ count:Int,_ initialized:Double,_ started:Double,_ cpuStart:Double,_ rows:[[String:Any]])throws{
 let wall=now()-started,used=cpu()-cpuStart;var r=rusage();getrusage(RUSAGE_SELF,&r)
 let out:[String:Any]=["client":client,"rounds":rounds,"chunks":chunks,"sessions":count,"initialization_ms":initialized,"import_ms":0,"prompt_wall_ms":wall,"prompt_cpu_ms":used,"peak_client_rss_mib":Double(r.ru_maxrss)/1048576,"events":rounds*count*chunks,"bytes":rounds*count*chunks*64,"turns":rows]
 let data=try JSONSerialization.data(withJSONObject:out,options:[.sortedKeys]);print(String(data:data,encoding:.utf8)!)
}

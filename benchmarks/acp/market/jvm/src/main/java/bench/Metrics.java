package bench;
import java.lang.management.ManagementFactory;
import java.util.*;
import com.fasterxml.jackson.databind.ObjectMapper;

public final class Metrics {
 static {System.load(System.getProperty("bench.resources.library"));}
 private static native long peakRssBytes();
 public static double now(){return System.nanoTime()/1e6;}
 public static double cpu(){return ((com.sun.management.OperatingSystemMXBean)ManagementFactory.getOperatingSystemMXBean()).getProcessCpuTime()/1e6;}
 public static final class Sample {
  public final double start=now();public Double first=null;public int events=0,bytes=0;
  public synchronized void observe(String text){if(text.isEmpty())return;if(first==null)first=now()-start;events++;bytes+=text.getBytes(java.nio.charset.StandardCharsets.UTF_8).length;}
  public synchronized Map<String,Object> finish(int session,int round,int chunks){
   if(events!=chunks||bytes!=chunks*64||first==null)throw new AssertionError("Lost events: "+events+"/"+bytes);
   return Map.of("session",session,"round",round,"elapsed_ms",now()-start,"first_text_ms",first,"events",events,"bytes",bytes,"passed",true);
  }
 }
 public static void print(String client,int rounds,int chunks,int sessions,double initialization,double started,double cpuStart,List<Map<String,Object>> turns)throws Exception{
  double wall=now()-started,used=cpu()-cpuStart;
  Map<String,Object> out=new LinkedHashMap<>();out.put("client",client);out.put("rounds",rounds);out.put("chunks",chunks);out.put("sessions",sessions);out.put("initialization_ms",initialization);out.put("import_ms",0);out.put("prompt_wall_ms",wall);out.put("prompt_cpu_ms",used);out.put("peak_client_rss_mib",peakRssBytes()/1048576.0);out.put("events",rounds*sessions*chunks);out.put("bytes",rounds*sessions*chunks*64);out.put("turns",turns);
  System.out.println(new ObjectMapper().writeValueAsString(out));
 }
}

#include <jni.h>
#include <sys/resource.h>

/* Measurement only. No JNI is used in the timed ACP request or event path. */
JNIEXPORT jlong JNICALL Java_bench_Metrics_peakRssBytes(JNIEnv *env, jclass cls) {
    (void)env;
    (void)cls;
    struct rusage usage;
    if (getrusage(RUSAGE_SELF, &usage) != 0) return -1;
#ifdef __APPLE__
    return (jlong)usage.ru_maxrss;
#else
    return (jlong)usage.ru_maxrss * 1024;
#endif
}

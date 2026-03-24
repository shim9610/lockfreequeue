#include "include/lockfree_queue.h"
#include "include/lockfree_queue_static.h"
#include <pthread.h>
#include <stdio.h>
#include <time.h>

#define BENCH_COUNT    10000000ULL
#define TEST_COUNT     100000ULL
#define ROUNDS         5

// 정적 큐 타입 생성
DEFINE_ALL_STATIC_QUEUES(64)
DEFINE_ALL_STATIC_QUEUES(256)
DEFINE_ALL_STATIC_QUEUES(1024)
DEFINE_ALL_STATIC_QUEUES(4096)
DEFINE_ALL_STATIC_QUEUES(65536)

static double elapsed_ns(struct timespec *start, struct timespec *end) {
    return (double)(end->tv_sec - start->tv_sec) * 1e9
         + (double)(end->tv_nsec - start->tv_nsec);
}

// ============================================================
// 동적 큐 벤치마크 스레드 함수
// ============================================================

// -- Basic --
typedef struct { BasicQueue *q; uint64_t count; } BasicArgs;
static void *basic_producer(void *arg) {
    BasicArgs *a = arg;
    for (uint64_t i = 0; i < a->count; i++) while (!basic_push(a->q, i)) ;
    return NULL;
}
static void *basic_consumer(void *arg) {
    BasicArgs *a = arg; uint64_t val;
    struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s);
    for (uint64_t i = 0; i < a->count; i++) while (!basic_pop(a->q, &val)) ;
    clock_gettime(CLOCK_MONOTONIC, &e);
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns;
}

// -- Padded --
typedef struct { PaddedQueue *q; uint64_t count; } PaddedArgs;
static void *padded_producer(void *arg) {
    PaddedArgs *a = arg;
    for (uint64_t i = 0; i < a->count; i++) while (!padded_push(a->q, i)) ;
    return NULL;
}
static void *padded_consumer(void *arg) {
    PaddedArgs *a = arg; uint64_t val;
    struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s);
    for (uint64_t i = 0; i < a->count; i++) while (!padded_pop(a->q, &val)) ;
    clock_gettime(CLOCK_MONOTONIC, &e);
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns;
}

// -- Cached --
typedef struct { CachedQueue *q; uint64_t count; } CachedArgs;
static void *cached_producer(void *arg) {
    CachedArgs *a = arg; uint32_t ch = 0;
    for (uint64_t i = 0; i < a->count; i++) while (!cached_push(a->q, i, &ch)) ;
    return NULL;
}
static void *cached_consumer(void *arg) {
    CachedArgs *a = arg; uint64_t val; uint32_t ct = 0;
    struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s);
    for (uint64_t i = 0; i < a->count; i++) while (!cached_pop(a->q, &val, &ct)) ;
    clock_gettime(CLOCK_MONOTONIC, &e);
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns;
}

// -- Masked --
typedef struct { MaskedQueue *q; uint64_t count; } MaskedArgs;
static void *masked_producer(void *arg) {
    MaskedArgs *a = arg; uint32_t ch = 0;
    for (uint64_t i = 0; i < a->count; i++) while (!masked_push(a->q, i, &ch)) ;
    return NULL;
}
static void *masked_consumer(void *arg) {
    MaskedArgs *a = arg; uint64_t val; uint32_t ct = 0;
    struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s);
    for (uint64_t i = 0; i < a->count; i++) while (!masked_pop(a->q, &val, &ct)) ;
    clock_gettime(CLOCK_MONOTONIC, &e);
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns;
}

// ============================================================
// 동적 큐 벤치마크 러너 (1회)
// ============================================================
#define RUN_DYN(MODE, QTYPE, INIT, DESTROY, PROD, CONS, cap, count, ops_out, ns_out) do { \
    QTYPE q; INIT(&q, cap); \
    MODE##Args pa = {&q, count}, ca = {&q, count}; \
    pthread_t pt, ct; \
    pthread_create(&pt, NULL, MODE##_producer, &pa); \
    pthread_create(&ct, NULL, MODE##_consumer, &ca); \
    pthread_join(pt, NULL); \
    void *ret; pthread_join(ct, &ret); \
    double total_ns = *(double *)ret; free(ret); \
    *(ops_out) = (double)(count) / total_ns * 1e3; \
    *(ns_out) = total_ns / (double)(count); \
    DESTROY(&q); \
} while(0)

// ============================================================
// 정적 큐 벤치마크 — 매크로로 스레드 함수 + 러너 생성
// ============================================================
#define DEFINE_STATIC_BENCH(MODE, CAP, PUSH_FN, POP_FN, HAS_CACHE) \
\
typedef struct { void *q; uint64_t count; } S##MODE##Args_##CAP; \
\
static void *s##MODE##_producer_##CAP(void *arg) { \
    S##MODE##Args_##CAP *a = arg; \
    HAS_CACHE \
    for (uint64_t i = 0; i < a->count; i++) \
        while (!PUSH_FN((void*)a->q, i HAS_CACHE##_ARG)) ; \
    return NULL; \
} \
\
static void *s##MODE##_consumer_##CAP(void *arg) { \
    S##MODE##Args_##CAP *a = arg; uint64_t val; \
    HAS_CACHE \
    struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s); \
    for (uint64_t i = 0; i < a->count; i++) \
        while (!POP_FN((void*)a->q, &val HAS_CACHE##_ARG)) ; \
    clock_gettime(CLOCK_MONOTONIC, &e); \
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns; \
}

// 매크로가 너무 복잡해지므로, 정적 벤치는 직접 각 모드×용량 조합의 러너를 생성
#define DEFINE_STATIC_RUNNER(MODE, CAP, QTYPE, INIT_FN, PUSH_EXPR, POP_EXPR) \
static void run_s##MODE##_##CAP(uint64_t count, double *ops_out, double *ns_out) { \
    QTYPE *q = malloc(sizeof(QTYPE)); \
    INIT_FN(q); \
    typedef struct { QTYPE *q; uint64_t count; } Args; \
    Args pa = {q, count}, ca = {q, count}; \
    \
    pthread_t pt, ct; \
    pthread_create(&pt, NULL, (void*(*)(void*))s##MODE##_prod_##CAP, &pa); \
    pthread_create(&ct, NULL, (void*(*)(void*))s##MODE##_cons_##CAP, &ca); \
    pthread_join(pt, NULL); \
    void *ret; pthread_join(ct, &ret); \
    double total_ns = *(double *)ret; free(ret); \
    *ops_out = (double)count / total_ns * 1e3; \
    *ns_out = total_ns / (double)count; \
    free(q); \
}

// 매크로 지옥을 피하고, 각 (모드, 용량)별 스레드 함수를 직접 생성하는 매크로
#define STATIC_BASIC_FUNCS(CAP) \
static void *sb_prod_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SBasicQueue_##CAP *q = (void*)a[0]; \
    for (uint64_t i = 0; i < count; i++) while (!sbasic_##CAP##_push(q, i)) ; \
    return NULL; \
} \
static void *sb_cons_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SBasicQueue_##CAP *q = (void*)a[0]; \
    uint64_t val; struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s); \
    for (uint64_t i = 0; i < count; i++) while (!sbasic_##CAP##_pop(q, &val)) ; \
    clock_gettime(CLOCK_MONOTONIC, &e); \
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns; \
}

#define STATIC_PADDED_FUNCS(CAP) \
static void *sp_prod_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SPaddedQueue_##CAP *q = (void*)a[0]; \
    for (uint64_t i = 0; i < count; i++) while (!spadded_##CAP##_push(q, i)) ; \
    return NULL; \
} \
static void *sp_cons_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SPaddedQueue_##CAP *q = (void*)a[0]; \
    uint64_t val; struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s); \
    for (uint64_t i = 0; i < count; i++) while (!spadded_##CAP##_pop(q, &val)) ; \
    clock_gettime(CLOCK_MONOTONIC, &e); \
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns; \
}

#define STATIC_CACHED_FUNCS(CAP) \
static void *sc_prod_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SCachedQueue_##CAP *q = (void*)a[0]; \
    uint32_t ch = 0; \
    for (uint64_t i = 0; i < count; i++) while (!scached_##CAP##_push(q, i, &ch)) ; \
    return NULL; \
} \
static void *sc_cons_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SCachedQueue_##CAP *q = (void*)a[0]; \
    uint64_t val; uint32_t ct = 0; struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s); \
    for (uint64_t i = 0; i < count; i++) while (!scached_##CAP##_pop(q, &val, &ct)) ; \
    clock_gettime(CLOCK_MONOTONIC, &e); \
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns; \
}

#define STATIC_MASKED_FUNCS(CAP) \
static void *sm_prod_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SMaskedQueue_##CAP *q = (void*)a[0]; \
    uint32_t ch = 0; \
    for (uint64_t i = 0; i < count; i++) while (!smasked_##CAP##_push(q, i, &ch)) ; \
    return NULL; \
} \
static void *sm_cons_##CAP(void *arg) { \
    uint64_t *a = arg; uint64_t count = a[1]; SMaskedQueue_##CAP *q = (void*)a[0]; \
    uint64_t val; uint32_t ct = 0; struct timespec s, e; clock_gettime(CLOCK_MONOTONIC, &s); \
    for (uint64_t i = 0; i < count; i++) while (!smasked_##CAP##_pop(q, &val, &ct)) ; \
    clock_gettime(CLOCK_MONOTONIC, &e); \
    double *ns = malloc(sizeof(double)); *ns = elapsed_ns(&s, &e); return ns; \
}

#define STATIC_ALL_FUNCS(CAP) \
    STATIC_BASIC_FUNCS(CAP) \
    STATIC_PADDED_FUNCS(CAP) \
    STATIC_CACHED_FUNCS(CAP) \
    STATIC_MASKED_FUNCS(CAP)

// 정적 벤치 러너 (1회)
#define RUN_STATIC(PREFIX, CAP, QTYPE, INIT_FN, count, ops_out, ns_out) do { \
    QTYPE *q = malloc(sizeof(QTYPE)); \
    INIT_FN(q); \
    uint64_t pa[2] = {(uint64_t)(uintptr_t)q, count}; \
    uint64_t ca[2] = {(uint64_t)(uintptr_t)q, count}; \
    pthread_t pt, ct; \
    pthread_create(&pt, NULL, PREFIX##_prod_##CAP, pa); \
    pthread_create(&ct, NULL, PREFIX##_cons_##CAP, ca); \
    pthread_join(pt, NULL); \
    void *ret; pthread_join(ct, &ret); \
    double total_ns = *(double *)ret; free(ret); \
    *(ops_out) = (double)(count) / total_ns * 1e3; \
    *(ns_out) = total_ns / (double)(count); \
    free(q); \
} while(0)

// 정적 스레드 함수 생성
STATIC_ALL_FUNCS(64)
STATIC_ALL_FUNCS(256)
STATIC_ALL_FUNCS(1024)
STATIC_ALL_FUNCS(4096)
STATIC_ALL_FUNCS(65536)

// ============================================================
// 5회 평균 헬퍼
// ============================================================
typedef void (*bench_fn)(uint32_t cap, uint64_t count, double *ops, double *ns);

static void avg_dyn(bench_fn fn, uint32_t cap, uint64_t count, double *ops_out, double *ns_out) {
    double to = 0, tn = 0;
    for (int r = 0; r < ROUNDS; r++) {
        double o, n; fn(cap, count, &o, &n); to += o; tn += n;
    }
    *ops_out = to / ROUNDS; *ns_out = tn / ROUNDS;
}

// 동적 벤치 래퍼
static void run_basic(uint32_t cap, uint64_t count, double *ops, double *ns) {
    BasicQueue q; basic_init(&q, cap);
    BasicArgs pa = {&q, count}, ca = {&q, count};
    pthread_t pt, ct;
    pthread_create(&pt, NULL, basic_producer, &pa);
    pthread_create(&ct, NULL, basic_consumer, &ca);
    pthread_join(pt, NULL);
    void *ret; pthread_join(ct, &ret);
    *ops = (double)count / *(double*)ret * 1e3; *ns = *(double*)ret / (double)count;
    free(ret); basic_destroy(&q);
}
static void run_padded(uint32_t cap, uint64_t count, double *ops, double *ns) {
    PaddedQueue q; padded_init(&q, cap);
    PaddedArgs pa = {&q, count}, ca = {&q, count};
    pthread_t pt, ct;
    pthread_create(&pt, NULL, padded_producer, &pa);
    pthread_create(&ct, NULL, padded_consumer, &ca);
    pthread_join(pt, NULL);
    void *ret; pthread_join(ct, &ret);
    *ops = (double)count / *(double*)ret * 1e3; *ns = *(double*)ret / (double)count;
    free(ret); padded_destroy(&q);
}
static void run_cached(uint32_t cap, uint64_t count, double *ops, double *ns) {
    CachedQueue q; cached_init(&q, cap);
    CachedArgs pa = {&q, count}, ca = {&q, count};
    pthread_t pt, ct;
    pthread_create(&pt, NULL, cached_producer, &pa);
    pthread_create(&ct, NULL, cached_consumer, &ca);
    pthread_join(pt, NULL);
    void *ret; pthread_join(ct, &ret);
    *ops = (double)count / *(double*)ret * 1e3; *ns = *(double*)ret / (double)count;
    free(ret); cached_destroy(&q);
}
static void run_masked(uint32_t cap, uint64_t count, double *ops, double *ns) {
    MaskedQueue q; masked_init(&q, cap);
    MaskedArgs pa = {&q, count}, ca = {&q, count};
    pthread_t pt, ct;
    pthread_create(&pt, NULL, masked_producer, &pa);
    pthread_create(&ct, NULL, masked_consumer, &ca);
    pthread_join(pt, NULL);
    void *ret; pthread_join(ct, &ret);
    *ops = (double)count / *(double*)ret * 1e3; *ns = *(double*)ret / (double)count;
    free(ret); masked_destroy(&q);
}

// ============================================================
// main
// ============================================================
int main(void) {
    // === 정확성 테스트 ===
    printf("=== correctness ===\n");
    #define VERIFY(MODE, QTYPE, INIT, PUSH, POP, DESTROY, name, cap) do { \
        QTYPE q; INIT(&q, cap); \
        for (uint64_t i = 0; i < TEST_COUNT; i++) while (!PUSH) ; \
        uint64_t val; \
        for (uint64_t i = 0; i < TEST_COUNT; i++) { \
            while (!POP) ; \
            if (val != i) { fprintf(stderr, name " FAIL\n"); exit(1); } \
        } \
        DESTROY(&q); \
        printf("  " name ": OK\n"); \
    } while(0)

    // 동적 basic — 멀티스레드 정확성
    {
        BasicQueue q; basic_init(&q, 1024);
        BasicArgs pa = {&q, TEST_COUNT};
        pthread_t pt;
        pthread_create(&pt, NULL, basic_producer, &pa);

        uint64_t val;
        for (uint64_t i = 0; i < TEST_COUNT; i++) {
            while (!basic_pop(&q, &val)) ;
            if (val != i) { fprintf(stderr, "dyn basic FAIL\n"); exit(1); }
        }
        pthread_join(pt, NULL);
        basic_destroy(&q);
        printf("  dynamic basic : OK\n");
    }
    // 동적 cached
    {
        CachedQueue q; cached_init(&q, 1024);
        CachedArgs pa = {&q, TEST_COUNT};
        pthread_t pt;
        pthread_create(&pt, NULL, cached_producer, &pa);

        uint64_t val; uint32_t ctail = 0;
        for (uint64_t i = 0; i < TEST_COUNT; i++) {
            while (!cached_pop(&q, &val, &ctail)) ;
            if (val != i) { fprintf(stderr, "dyn cached FAIL\n"); exit(1); }
        }
        pthread_join(pt, NULL);
        cached_destroy(&q);
        printf("  dynamic cached: OK\n");
    }
    // 정적 basic
    {
        SBasicQueue_1024 *q = malloc(sizeof(*q)); sbasic_1024_init(q);
        uint64_t args[2] = {(uint64_t)(uintptr_t)q, TEST_COUNT};
        pthread_t pt;
        pthread_create(&pt, NULL, sb_prod_1024, args);

        uint64_t val;
        for (uint64_t i = 0; i < TEST_COUNT; i++) {
            while (!sbasic_1024_pop(q, &val)) ;
            if (val != i) { fprintf(stderr, "static basic FAIL\n"); exit(1); }
        }
        pthread_join(pt, NULL);
        free(q);
        printf("  static  basic : OK\n");
    }
    // 정적 cached
    {
        SCachedQueue_1024 *q = malloc(sizeof(*q)); scached_1024_init(q);
        uint64_t args[2] = {(uint64_t)(uintptr_t)q, TEST_COUNT};
        pthread_t pt;
        pthread_create(&pt, NULL, sc_prod_1024, args);

        uint64_t val; uint32_t ctail = 0;
        for (uint64_t i = 0; i < TEST_COUNT; i++) {
            while (!scached_1024_pop(q, &val, &ctail)) ;
            if (val != i) { fprintf(stderr, "static cached FAIL\n"); exit(1); }
        }
        pthread_join(pt, NULL);
        free(q);
        printf("  static  cached: OK\n");
    }
    printf("\n");

    // === 동적 벤치마크 ===
    printf("=== dynamic (malloc) === [%d rounds avg]\n", ROUNDS);
    printf("%8s | %12s %8s | %12s %8s | %12s %8s | %12s %8s\n",
           "cap", "basic M/s", "ns/op", "padded M/s", "ns/op",
           "cached M/s", "ns/op", "masked M/s", "ns/op");
    for (int i = 0; i < 105; i++) putchar('-'); putchar('\n');

    uint32_t caps[] = {64, 256, 1024, 4096, 65536};
    for (int i = 0; i < 5; i++) {
        uint32_t cap = caps[i];
        double bo, bn, po, pn, co, cn, mo, mn;
        avg_dyn(run_basic,  cap, BENCH_COUNT, &bo, &bn);
        avg_dyn(run_padded, cap, BENCH_COUNT, &po, &pn);
        avg_dyn(run_cached, cap, BENCH_COUNT, &co, &cn);
        avg_dyn(run_masked, cap, BENCH_COUNT, &mo, &mn);
        printf("%8u | %9.2f M/s %5.1f ns | %9.2f M/s %5.1f ns | %9.2f M/s %5.1f ns | %9.2f M/s %5.1f ns\n",
               cap, bo, bn, po, pn, co, cn, mo, mn);
    }
    printf("\n");

    // === 정적 벤치마크 ===
    printf("=== static (compile-time) === [%d rounds avg]\n", ROUNDS);
    printf("%8s | %12s %8s | %12s %8s | %12s %8s | %12s %8s\n",
           "cap", "basic M/s", "ns/op", "padded M/s", "ns/op",
           "cached M/s", "ns/op", "masked M/s", "ns/op");
    for (int i = 0; i < 105; i++) putchar('-'); putchar('\n');

    #define STATIC_ROW(CAP) do { \
        double sbo=0,sbn=0,spo=0,spn=0,sco=0,scn=0,smo=0,smn=0; \
        for (int r = 0; r < ROUNDS; r++) { \
            double o, n; \
            RUN_STATIC(sb, CAP, SBasicQueue_##CAP,  sbasic_##CAP##_init,  BENCH_COUNT, &o, &n); sbo+=o; sbn+=n; \
            RUN_STATIC(sp, CAP, SPaddedQueue_##CAP, spadded_##CAP##_init, BENCH_COUNT, &o, &n); spo+=o; spn+=n; \
            RUN_STATIC(sc, CAP, SCachedQueue_##CAP, scached_##CAP##_init, BENCH_COUNT, &o, &n); sco+=o; scn+=n; \
            RUN_STATIC(sm, CAP, SMaskedQueue_##CAP, smasked_##CAP##_init, BENCH_COUNT, &o, &n); smo+=o; smn+=n; \
        } \
        printf("%8d | %9.2f M/s %5.1f ns | %9.2f M/s %5.1f ns | %9.2f M/s %5.1f ns | %9.2f M/s %5.1f ns\n", \
               CAP, sbo/ROUNDS, sbn/ROUNDS, spo/ROUNDS, spn/ROUNDS, \
               sco/ROUNDS, scn/ROUNDS, smo/ROUNDS, smn/ROUNDS); \
    } while(0)

    STATIC_ROW(64);
    STATIC_ROW(256);
    STATIC_ROW(1024);
    STATIC_ROW(4096);
    STATIC_ROW(65536);

    return 0;
}

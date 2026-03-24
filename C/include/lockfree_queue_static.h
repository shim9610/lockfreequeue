#ifndef LOCKFREE_QUEUE_STATIC_H
#define LOCKFREE_QUEUE_STATIC_H

#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>

#define CACHE_LINE 64

/*
 * C에서 정적 배열 큐를 생성하는 매크로 (Rust의 const generic 대응)
 *
 * DEFINE_STATIC_QUEUES(1024) 호출 시:
 *   SBasicQueue_1024, SPaddedQueue_1024, SCachedQueue_1024, SMaskedQueue_1024
 *   및 각각의 init/push/pop 함수가 생성됨
 *
 * 컴파일러가 CAP를 상수로 알기 때문에 % CAP → & (CAP-1) 자동 최적화 가능
 */

// ── 헬퍼: power-of-2 계산 ──────────────────────────────────
#define NEXT_POW2(v) \
    (1u << (32 - __builtin_clz((v) - 1)))

// ============================================================
// Static Basic — 정적 배열, modulo, 캐싱 없음, 패딩 없음
// ============================================================
#define DEFINE_STATIC_BASIC(CAP) \
\
typedef struct { \
    uint64_t buffer[CAP]; \
    atomic_uint_fast32_t head; \
    atomic_uint_fast32_t tail; \
} SBasicQueue_##CAP; \
\
static inline void sbasic_##CAP##_init(SBasicQueue_##CAP *q) { \
    atomic_init(&q->head, 0); \
    atomic_init(&q->tail, 0); \
} \
\
static inline bool sbasic_##CAP##_push(SBasicQueue_##CAP *q, uint64_t value) { \
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed); \
    uint32_t next = (tail + 1) % CAP; \
    if (next == atomic_load_explicit(&q->head, memory_order_acquire)) \
        return false; \
    q->buffer[tail] = value; \
    atomic_store_explicit(&q->tail, next, memory_order_release); \
    return true; \
} \
\
static inline bool sbasic_##CAP##_pop(SBasicQueue_##CAP *q, uint64_t *value) { \
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed); \
    if (head == atomic_load_explicit(&q->tail, memory_order_acquire)) \
        return false; \
    *value = q->buffer[head]; \
    atomic_store_explicit(&q->head, (head + 1) % CAP, memory_order_release); \
    return true; \
}

// ============================================================
// Static Padded — 정적 배열, modulo, 캐싱 없음, 캐시라인 패딩
// ============================================================
#define DEFINE_STATIC_PADDED(CAP) \
\
typedef struct { \
    uint64_t buffer[CAP]; \
    char _pad1[CACHE_LINE - sizeof(atomic_uint_fast32_t)]; \
    atomic_uint_fast32_t head; \
    char _pad2[CACHE_LINE - sizeof(atomic_uint_fast32_t)]; \
    atomic_uint_fast32_t tail; \
} SPaddedQueue_##CAP; \
\
static inline void spadded_##CAP##_init(SPaddedQueue_##CAP *q) { \
    atomic_init(&q->head, 0); \
    atomic_init(&q->tail, 0); \
} \
\
static inline bool spadded_##CAP##_push(SPaddedQueue_##CAP *q, uint64_t value) { \
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed); \
    uint32_t next = (tail + 1) % CAP; \
    if (next == atomic_load_explicit(&q->head, memory_order_acquire)) \
        return false; \
    q->buffer[tail] = value; \
    atomic_store_explicit(&q->tail, next, memory_order_release); \
    return true; \
} \
\
static inline bool spadded_##CAP##_pop(SPaddedQueue_##CAP *q, uint64_t *value) { \
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed); \
    if (head == atomic_load_explicit(&q->tail, memory_order_acquire)) \
        return false; \
    *value = q->buffer[head]; \
    atomic_store_explicit(&q->head, (head + 1) % CAP, memory_order_release); \
    return true; \
}

// ============================================================
// Static Cached — 정적 배열, modulo, cached index, 캐시라인 패딩
// ============================================================
#define DEFINE_STATIC_CACHED(CAP) \
\
typedef struct { \
    uint64_t buffer[CAP]; \
    char _pad1[CACHE_LINE - sizeof(atomic_uint_fast32_t)]; \
    atomic_uint_fast32_t head; \
    char _pad2[CACHE_LINE - sizeof(atomic_uint_fast32_t)]; \
    atomic_uint_fast32_t tail; \
} SCachedQueue_##CAP; \
\
static inline void scached_##CAP##_init(SCachedQueue_##CAP *q) { \
    atomic_init(&q->head, 0); \
    atomic_init(&q->tail, 0); \
} \
\
static inline bool scached_##CAP##_push(SCachedQueue_##CAP *q, uint64_t value, \
                                         uint32_t *cached_head) { \
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed); \
    uint32_t next = (tail + 1) % CAP; \
    if (next == *cached_head) { \
        *cached_head = atomic_load_explicit(&q->head, memory_order_acquire); \
        if (next == *cached_head) return false; \
    } \
    q->buffer[tail] = value; \
    atomic_store_explicit(&q->tail, next, memory_order_release); \
    return true; \
} \
\
static inline bool scached_##CAP##_pop(SCachedQueue_##CAP *q, uint64_t *value, \
                                        uint32_t *cached_tail) { \
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed); \
    if (head == *cached_tail) { \
        *cached_tail = atomic_load_explicit(&q->tail, memory_order_acquire); \
        if (head == *cached_tail) return false; \
    } \
    *value = q->buffer[head]; \
    atomic_store_explicit(&q->head, (head + 1) % CAP, memory_order_release); \
    return true; \
}

// ============================================================
// Static Masked — 정적 배열, 비트마스킹, cached index, 패딩
// ============================================================
#define DEFINE_STATIC_MASKED(CAP) \
\
typedef struct { \
    uint64_t buffer[CAP]; \
    char _pad1[CACHE_LINE - sizeof(atomic_uint_fast32_t)]; \
    atomic_uint_fast32_t head; \
    char _pad2[CACHE_LINE - sizeof(atomic_uint_fast32_t)]; \
    atomic_uint_fast32_t tail; \
} SMaskedQueue_##CAP; \
\
static inline void smasked_##CAP##_init(SMaskedQueue_##CAP *q) { \
    atomic_init(&q->head, 0); \
    atomic_init(&q->tail, 0); \
} \
\
static inline bool smasked_##CAP##_push(SMaskedQueue_##CAP *q, uint64_t value, \
                                         uint32_t *cached_head) { \
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed); \
    uint32_t next = tail + 1; \
    if ((next & (CAP - 1)) == (*cached_head & (CAP - 1))) { \
        *cached_head = atomic_load_explicit(&q->head, memory_order_acquire); \
        if ((next & (CAP - 1)) == (*cached_head & (CAP - 1))) return false; \
    } \
    q->buffer[tail & (CAP - 1)] = value; \
    atomic_store_explicit(&q->tail, next, memory_order_release); \
    return true; \
} \
\
static inline bool smasked_##CAP##_pop(SMaskedQueue_##CAP *q, uint64_t *value, \
                                        uint32_t *cached_tail) { \
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed); \
    if (head == *cached_tail) { \
        *cached_tail = atomic_load_explicit(&q->tail, memory_order_acquire); \
        if (head == *cached_tail) return false; \
    } \
    *value = q->buffer[head & (CAP - 1)]; \
    atomic_store_explicit(&q->head, head + 1, memory_order_release); \
    return true; \
}

// ── 전체 생성 매크로 ───────────────────────────────────────
#define DEFINE_ALL_STATIC_QUEUES(CAP) \
    DEFINE_STATIC_BASIC(CAP) \
    DEFINE_STATIC_PADDED(CAP) \
    DEFINE_STATIC_CACHED(CAP) \
    DEFINE_STATIC_MASKED(CAP)

#endif // LOCKFREE_QUEUE_STATIC_H

#ifndef LOCKFREE_QUEUE_H
#define LOCKFREE_QUEUE_H

#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define CACHE_LINE 64

// ============================================================
// 1단계: Basic — modulo, 캐싱 없음, 패딩 없음
// ============================================================
typedef struct {
    uint64_t *buffer;
    uint32_t capacity;
    atomic_uint_fast32_t head;
    atomic_uint_fast32_t tail;
} BasicQueue;

static inline void basic_init(BasicQueue *q, uint32_t capacity) {
    q->buffer = (uint64_t *)malloc(sizeof(uint64_t) * capacity);
    q->capacity = capacity;
    atomic_init(&q->head, 0);
    atomic_init(&q->tail, 0);
}

static inline void basic_destroy(BasicQueue *q) {
    free(q->buffer);
}

static inline bool basic_push(BasicQueue *q, uint64_t value) {
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed);
    uint32_t next_tail = (tail + 1) % q->capacity;
    if (next_tail == atomic_load_explicit(&q->head, memory_order_acquire))
        return false;
    q->buffer[tail] = value;
    atomic_store_explicit(&q->tail, next_tail, memory_order_release);
    return true;
}

static inline bool basic_pop(BasicQueue *q, uint64_t *value) {
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed);
    if (head == atomic_load_explicit(&q->tail, memory_order_acquire))
        return false;
    *value = q->buffer[head];
    atomic_store_explicit(&q->head, (head + 1) % q->capacity, memory_order_release);
    return true;
}

// ============================================================
// 2단계: Padded — modulo, 캐싱 없음, 캐시라인 패딩
// ============================================================
typedef struct {
    uint64_t *buffer;
    uint32_t capacity;
    char _pad1[CACHE_LINE - sizeof(uint64_t *) - sizeof(uint32_t)];
    atomic_uint_fast32_t head;
    char _pad2[CACHE_LINE - sizeof(atomic_uint_fast32_t)];
    atomic_uint_fast32_t tail;
} PaddedQueue;

static inline void padded_init(PaddedQueue *q, uint32_t capacity) {
    q->buffer = (uint64_t *)malloc(sizeof(uint64_t) * capacity);
    q->capacity = capacity;
    atomic_init(&q->head, 0);
    atomic_init(&q->tail, 0);
}

static inline void padded_destroy(PaddedQueue *q) {
    free(q->buffer);
}

static inline bool padded_push(PaddedQueue *q, uint64_t value) {
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed);
    uint32_t next_tail = (tail + 1) % q->capacity;
    if (next_tail == atomic_load_explicit(&q->head, memory_order_acquire))
        return false;
    q->buffer[tail] = value;
    atomic_store_explicit(&q->tail, next_tail, memory_order_release);
    return true;
}

static inline bool padded_pop(PaddedQueue *q, uint64_t *value) {
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed);
    if (head == atomic_load_explicit(&q->tail, memory_order_acquire))
        return false;
    *value = q->buffer[head];
    atomic_store_explicit(&q->head, (head + 1) % q->capacity, memory_order_release);
    return true;
}

// ============================================================
// 3단계: Cached — modulo, cached index, 캐시라인 패딩
// ============================================================
typedef struct {
    uint64_t *buffer;
    uint32_t capacity;
    char _pad1[CACHE_LINE - sizeof(uint64_t *) - sizeof(uint32_t)];
    atomic_uint_fast32_t head;
    char _pad2[CACHE_LINE - sizeof(atomic_uint_fast32_t)];
    atomic_uint_fast32_t tail;
} CachedQueue;

// Producer/Consumer 각각의 로컬 캐시는 bench_main에서 별도 변수로 관리

static inline void cached_init(CachedQueue *q, uint32_t capacity) {
    q->buffer = (uint64_t *)malloc(sizeof(uint64_t) * capacity);
    q->capacity = capacity;
    atomic_init(&q->head, 0);
    atomic_init(&q->tail, 0);
}

static inline void cached_destroy(CachedQueue *q) {
    free(q->buffer);
}

static inline bool cached_push(CachedQueue *q, uint64_t value,
                                uint32_t *cached_head) {
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed);
    uint32_t next_tail = (tail + 1) % q->capacity;
    if (next_tail == *cached_head) {
        *cached_head = atomic_load_explicit(&q->head, memory_order_acquire);
        if (next_tail == *cached_head)
            return false;
    }
    q->buffer[tail] = value;
    atomic_store_explicit(&q->tail, next_tail, memory_order_release);
    return true;
}

static inline bool cached_pop(CachedQueue *q, uint64_t *value,
                               uint32_t *cached_tail) {
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed);
    if (head == *cached_tail) {
        *cached_tail = atomic_load_explicit(&q->tail, memory_order_acquire);
        if (head == *cached_tail)
            return false;
    }
    *value = q->buffer[head];
    atomic_store_explicit(&q->head, (head + 1) % q->capacity, memory_order_release);
    return true;
}

// ============================================================
// 4단계: Masked — 비트마스킹(power-of-2), cached index, 캐시라인 패딩
// ============================================================
typedef struct {
    uint64_t *buffer;
    uint32_t capacity;
    uint32_t mask;
    char _pad1[CACHE_LINE - sizeof(uint64_t *) - sizeof(uint32_t) * 2];
    atomic_uint_fast32_t head;
    char _pad2[CACHE_LINE - sizeof(atomic_uint_fast32_t)];
    atomic_uint_fast32_t tail;
} MaskedQueue;

static inline uint32_t next_power_of_two(uint32_t v) {
    v--;
    v |= v >> 1; v |= v >> 2; v |= v >> 4;
    v |= v >> 8; v |= v >> 16;
    return v + 1;
}

static inline void masked_init(MaskedQueue *q, uint32_t capacity) {
    uint32_t cap = next_power_of_two(capacity);
    q->buffer = (uint64_t *)malloc(sizeof(uint64_t) * cap);
    q->capacity = cap;
    q->mask = cap - 1;
    atomic_init(&q->head, 0);
    atomic_init(&q->tail, 0);
}

static inline void masked_destroy(MaskedQueue *q) {
    free(q->buffer);
}

static inline bool masked_push(MaskedQueue *q, uint64_t value,
                                uint32_t *cached_head) {
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed);
    uint32_t next = tail + 1;
    if ((next & q->mask) == (*cached_head & q->mask)) {
        *cached_head = atomic_load_explicit(&q->head, memory_order_acquire);
        if ((next & q->mask) == (*cached_head & q->mask))
            return false;
    }
    q->buffer[tail & q->mask] = value;
    atomic_store_explicit(&q->tail, next, memory_order_release);
    return true;
}

static inline bool masked_pop(MaskedQueue *q, uint64_t *value,
                               uint32_t *cached_tail) {
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed);
    if (head == *cached_tail) {
        *cached_tail = atomic_load_explicit(&q->tail, memory_order_acquire);
        if (head == *cached_tail)
            return false;
    }
    *value = q->buffer[head & q->mask];
    atomic_store_explicit(&q->head, head + 1, memory_order_release);
    return true;
}

#endif // LOCKFREE_QUEUE_H

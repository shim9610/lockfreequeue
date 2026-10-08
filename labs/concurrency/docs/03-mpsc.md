# 기존 SPSC를 MPSC로 확장하기

기존 `src/queue.rs`의 cached/masked 버전을 출발점으로 한다. 노드를 계속 할당하는 큐 대신
시작할 때 확보한 슬롯을 재사용하므로, 이 실험에는 노드별 참조 카운트와 epoch가 필요 없다.
`Arc`는 큐 전체의 수명을 유지한다. 핸들 생성/복제/파괴 때만 참조 수가 바뀌고 push/pop마다 복제하지 않는다.

## SPSC에서 가능한 순서

```text
tail 읽기 → 그 슬롯에 값 쓰기 → tail을 Release로 공개
```

생산자가 하나라 같은 슬롯을 먼저 차지할 다른 생산자가 없다.
소비자는 tail의 Acquire를 통해 쓰기 완료를 확인한다.

생산자가 둘이면 둘 다 같은 tail을 읽고 같은 슬롯에 쓸 수 있다.
tail 자체가 atomic이어도 load와 store 사이의 슬롯 소유권까지 보장하지 않는다.
이를 native에서는 `lost_update`로, 실제 비원자 메모리 충돌은 Miri의 `broken_spsc`로 확인한다.

## CAS로 자리만 잡아도 끝이 아닌 이유

```text
P1: 슬롯 0 예약 → 잠시 멈춤
P2: 슬롯 1 예약 → 값 쓰기 완료
C : 슬롯 0을 읽으면 아직 값이 없다
```

예약용 tail을 바로 읽기 가능 위치로 사용하면 소비자가 미완성 슬롯을 읽는다.
그래서 이 예제는 각 슬롯에 sequence를 둔다. 논리 위치 p에 대해:

| sequence | 의미 |
| --- | --- |
| p | 생산자가 이번 차례의 슬롯을 확보할 수 있음 |
| p + 1 | 쓰기를 완료해 소비자가 읽을 수 있음 |
| p + N | 소비자가 읽고 다음 회차 생산자에게 돌려줌 |

실제 인덱스는 `p & (N - 1)`이다. 증가하는 sequence로 같은 슬롯의 서로 다른 회차를 구분한다.
덧셈은 wrapping으로 처리하고, `usize` 끝을 지나 재사용하는 테스트도 둔다.

1. 생산자가 슬롯 sequence를 Acquire로 확인한다.
2. tail CAS에 성공한 생산자 하나가 해당 슬롯을 차지한다.
3. 값을 쓴 뒤 sequence를 Release로 공개한다.
4. 소비자가 sequence를 Acquire로 확인하고 값을 이동시킨다.
5. 소비자가 sequence를 Release로 바꿔 슬롯 재사용을 허용한다.

tail CAS는 슬롯 번호를 예약할 뿐이므로 Relaxed를 쓴다. 실제 payload의 쓰기/읽기와 재사용은
슬롯 sequence의 Release/Acquire가 연결한다. 소비자는 한 명이므로 소비자끼리 CAS를 경쟁하지 않는다.

이 sequence 방식의 참고: Dmitry Vyukov의
[bounded MPMC queue](https://www.1024cores.net/home/lock-free-algorithms/queues/bounded-mpmc-queue).
여기서는 단일 소비자로 줄이고 Rust의 `UnsafeCell<MaybeUninit<T>>`와 소멸 처리를 붙였다.

## 예제의 계약과 진행 보장

`try_push` 실패는 입력 값을 그대로 돌려준다. `try_pop`은 값, `Empty`, `Pending`을 구분한다.
앞 슬롯의 생산자가 예약 후 멈추면 뒤 슬롯이 준비돼 있어도 FIFO 소비는 기다려야 한다.
이 구현은 mutex를 쓰지 않지만 **엄밀한 lock-free 진행 보장을 주장하지 않는다.**
이 차이 자체가 CAS를 공부할 때 확인해야 할 내용이다. 예약 후 공개 전에는 사용자 콜백이나 할당을 하지 않는다.

채널의 close/disconnect, async 대기, 취소 프로토콜은 구현하지 않는다.
소비자가 먼저 사라져도 마지막 생산자 핸들이 내려갈 때 남은 값은 파괴된다.
소비자가 없는 상태에서 재시도 루프를 무한히 돌리지 않는 것은 호출자 책임이다.

## 최적화 범위

- 고정된 2의 거듭제곱 용량, 슬롯 재사용, 마스킹.
- head와 tail을 64바이트 정렬 wrapper로 분리. 64는 이 실험의 설정이며 모든 CPU의 보편 상수가 아니다.
- SPSC 기준 구현의 상대편 인덱스 캐싱은 유지.
- MPSC는 슬롯별 sequence를 사용한다. SPSC의 cached_tail을 예약 tail에 그대로 적용하지 않는다.
- push/pop 중 할당·노드별 회수·Arc 복제 없음.

배치 예약, 생산자별 서브큐, SIMD, NUMA 튜닝까지 확장하지 않는다.

## 기존 SPSC와 비교용 SPSC

루트의 기존 실험은 보존한다. `labs/concurrency/src/spsc.rs`는 같은 cached/masked 구조를 작게 옮기되,
공유 상태에서 쓰는 슬롯을 `UnsafeCell<MaybeUninit<T>>`로 표현하고,
남은 T는 `assume_init_drop()`으로 파괴하며, full이면 T를 반환한다.
원래 코드의 결과 숫자를 새 코드의 기준값으로 대신 쓰지 않고 같은 환경에서 다시 측정한다.

SPSC는 원래 규칙대로 N - 1개, MPSC는 N개 슬롯을 사용한다. CSV에 두 용량을 모두 기록한다.
같은 N이어도 MPSC에는 슬롯별 sequence 메모리가 더 있으므로 동일 메모리 사용량 비교는 아니다.

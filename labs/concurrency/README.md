# Concurrency experiments

기존 루트 패키지와 독립적으로 실행하는 Rust 동시성 실험 패키지다. **표준 라이브러리만 사용한다.**

## 구성

| 경로 | 기능 |
| --- | --- |
| `src/list.rs` | AtomicPtr CAS 연결, 삭제 표시, 직접 관리하는 노드 참조 수 |
| `src/reclaim.rs` | 직접 구현한 Guard와 지연 해제 |
| `src/mpsc.rs` | CAS 예약과 슬롯 sequence를 사용하는 고정 용량 MPSC |
| `src/spsc.rs` | cached/masked 구조의 비교용 SPSC |
| `src/delivery.rs` | u64 상위 4비트 생산자 ID + 하위 60비트 카운터, 누락·중복 집계 |
| `src/bin/list_walkthrough.rs` | 연결 해제·회수 예약·소멸 카운터 확인 |
| `src/bin/delivery_check.rs` | SPSC/MPSC와 잘못된 다중 생산자 모델의 전송 결과 검사 |
| `src/bin/lost_update.rs` | atomic payload를 사용한 결정적인 lost update 재현 |
| `src/bin/broken_spsc.rs` | Miri에서 검출할 고의적인 데이터 레이스 |
| `src/bin/queue_bench.rs` | 스레드 간 전송 측정과 같은 스레드에서 push/pop하는 대조군 |
| `tests/correctness.rs` | FIFO, 누락·중복, 소멸, 동시 접근 검사 |

## 빌드와 실행

이 디렉터리에서 실행한다. Rust 1.99.0, Miri nightly-2026-10-06에서 검증했다.

```sh
cargo test --locked
cargo run --locked --bin list_walkthrough
cargo run --locked --release --bin delivery_check -- 100000 4
cargo run --locked --release --bin queue_bench -- --items 3000000 --rounds 5
bash scripts/check.sh
```

```sh
rustup toolchain install nightly-2026-10-06 --profile minimal --component miri,rust-src
bash scripts/check-miri.sh
```

`delivery_check` 인수는 생산자별 목표 개수와 생산자 수다. 각 생산자가 `0..target`을 보내며,
수신 총수뿐 아니라 개별 카운터의 도착 여부를 기록한다. 생산 완료 후 큐를 비워 검사를 끝내므로
누락된 값이 영원히 오기를 기다리지 않는다. 30초 제한에 걸리면 미완료로 실패하고 누락 총계를 보고하지 않는다.

`broken_spsc_atomic_payload_model`은 payload도 atomic으로 만들어 native UB를 피한 오류 모델이다.
실제 비원자 쓰기의 data race는 `broken_spsc`로 Miri에서 따로 확인한다. 이 실행 파일은 native 실행을 거부한다.

## 구현 범위

- 리스트는 앞쪽 삽입, 삭제 표시, 삭제된 prefix 분리와 clear를 지원한다. 정렬·임의 위치 삭제는 없다.
- `list.pin()`의 Guard로 읽기 구간을 보호한다. 다른 리스트의 Guard는 거부한다. Entry는 Guard/List보다 오래 유지할 수 있다.
- 회수기는 **Crossbeam의 epoch 구현이 아니다.** 전역 독자 수가 0일 때 분리된 예약 목록을 회수하는 작은 예제다. 오래 유지되는 Guard는 회수를 지연시킨다.
- 포인터를 읽기 전에 pin하고, 연결 해제 후 참조 수가 0이 되면 예약한다. 이 구현의 안전성 논증은 pin·head 접근·예약 목록의 SeqCst 순서에 의존한다.
- MPSC에는 노드별 참조 수나 Guard가 없다. Arc는 큐 전체의 수명만 관리한다.
- MPSC는 예약한 생산자가 멈추면 FIFO 소비가 `Pending` 상태가 된다. 엄밀한 lock-free 진행 보장은 없다.
- 큐의 close/disconnect/async 대기는 구현하지 않는다.

[검증 환경·결과·계측 조건](VALIDATION.md)을 참고한다.

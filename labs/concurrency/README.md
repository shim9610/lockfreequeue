# Concurrency experiments

기존 루트 패키지와 독립적으로 실행하는 Rust 동시성 실험 패키지다.

## 구성

| 경로 | 기능 |
| --- | --- |
| `src/list.rs` | CAS 연결, 삭제 표시, 참조 수와 epoch 회수를 사용하는 단일 연결 리스트 |
| `src/mpsc.rs` | CAS 예약과 슬롯 sequence를 사용하는 고정 용량 MPSC |
| `src/spsc.rs` | cached/masked 구조의 비교용 SPSC |
| `src/bin/list_walkthrough.rs` | 연결 해제·회수 예약·소멸 카운터 확인 |
| `src/bin/skipmap_leak.rs` | Crossbeam 이슈 #1343 재현 |
| `src/bin/lost_update.rs` | atomic payload를 사용한 lost update 재현 |
| `src/bin/broken_spsc.rs` | Miri에서 검출할 고의적인 데이터 레이스 |
| `src/bin/queue_bench.rs` | SPSC 1P / MPSC 1P·2P·4P 전송량 측정 |
| `tests/correctness.rs` | FIFO, 누락·중복, 소멸, 동시 접근 검사 |

## 빌드와 실행

이 디렉터리에서 실행한다. Rust 1.99.0, Miri nightly-2026-10-06에서 검증했다.
Crossbeam 의존성은 동일한 git revision으로 고정하며 자체 Cargo.lock을 사용한다.

```sh
cargo test --locked
cargo run --locked --bin list_walkthrough
cargo run --locked --bin lost_update
cargo run --locked --release --bin queue_bench -- --items 3000000 --rounds 5
bash scripts/check.sh
```

```sh
rustup toolchain install nightly-2026-10-06 --profile minimal --component miri,rust-src
bash scripts/check-miri.sh
bash scripts/check-repro.sh
```

`check-miri.sh`는 정상 테스트의 통과와 `broken_spsc`의 data race 검출을 각각 확인한다.
`broken_spsc`는 native 실행을 거부한다. `check-repro.sh`는 고정된 upstream의 소멸 누락과
`--clear --cleanup` 적용 시 회수를 별도 프로세스로 확인한다. 이 스크립트의 원본 재현 실패는 예상한 결과다.

## 구현 범위

- 연결 리스트는 앞쪽 삽입, 삭제 표시, 삭제된 prefix 분리와 clear를 지원한다. 정렬·임의 위치 삭제는 없다.
- 각 리스트의 collector에서 얻은 Guard를 사용해야 한다. Entry는 Guard/List보다 오래 유지할 수 있다.
- MPSC에는 노드별 참조 수나 epoch가 없다. Arc는 큐 전체의 수명만 관리한다.
- MPSC는 예약한 생산자가 멈추면 FIFO 소비가 `Pending` 상태가 된다. 엄밀한 lock-free 진행 보장은 없다.
- 큐의 close/disconnect/async 대기는 구현하지 않는다.

[검증 환경·결과·벤치마크](VALIDATION.md)와 [원본 실행 로그](results/2026-10-08/)를 참고한다.

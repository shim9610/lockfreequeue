# 검증과 비교 실험

## 2026-10-08 실행 환경

- 원본 저장소 기준: `bfd96d016e434ec3c7914cef5ac3229c7eaae921`.
- Debian 13, Linux 6.18.44, x86_64, KVM VM.
- 표시된 CPU: Intel Xeon Platinum 8370C @ 2.80GHz, vCPU 5개.
- cgroup CPU quota: `400000 100000` = 약 4 CPU 분량. 스레드 고정 없음.
- Native: rustc 1.99.0 (`b940084d7`, LLVM 23.1.1).
- Miri: nightly-2026-10-06, rustc 1.101.0-nightly (`ea137335b`, LLVM 23.1.3).
- 외부 의존성 없음. `cargo tree --locked` 결과는 `concurrency-lab` 한 패키지다.

## 검증 결과

| 검사 | 결과 |
| --- | --- |
| 기존 루트 `cargo test --locked` | 기존 테스트 8개 통과 |
| 새 패키지 native tests | unit 4개 + integration 13개 = 17개 통과 |
| 새 패키지 Miri | 같은 17개 통과 |
| `list_walkthrough` | native/Miri 모두 할당 2, 회수 예약 2, 실제 소멸 2 |
| `delivery_check 100000 4` | SPSC 10만 개, MPSC 40만 개: 누락·중복·범위 밖 값 0 |
| `lost_update` | native에서 생산 2회 시도 → published 1, 의도한 오류 재현 |
| `broken_spsc` | Miri에서 non-atomic write 간 data race 검출, **예상한 실패** |
| Clippy | 모든 target/feature, `-D warnings` 통과 |
| rustfmt | 통과 |

Miri에는 `-Zmiri-strict-provenance -Zmiri-symbolic-alignment-check`를 사용했다.
별칭 검사나 누수 검사를 끄지 않았다. Miri는 코드를 실행하는 검사 도구이며 정적 분석이나
가능한 모든 스레드 실행 순서의 증명은 아니다. Miri의 반복 횟수는 짧게 줄이고 같은 assertion을 유지한다.
ASan/TSan/Loom 및 다른 CPU 아키텍처 검증은 이 실험에서 실행하지 않았다.

테스트는 다음을 다룬다.

- 삭제 표시/연결 해제/회수 예약/소멸의 구분, pinned borrow와 Entry의 서로 다른 수명.
- Entry 복제, 다른 스레드로 이동, List보다 오래 사는 Entry.
- 삽입/순회/삭제 표시/help/clear가 겹칠 때 소멸 누락·중복 없음.
- 리스트별 ReadDomain을 사용하며 다른 domain의 Guard는 거부.
- 다른 스레드가 clear해도 기존 Guard로 빌린 값은 마지막 읽기까지 유효.
- MPSC 4생산자, 작은/큰 버퍼, 모든 ID의 누락·중복 및 생산자별 순서 검사.
- full일 때 값 반환, wraparound, ZST, 남은 비-Copy 값과 핸들의 파괴 순서.
- 먼저 예약한 생산자가 멈추고 뒤 생산자가 공개했을 때 `Pending` 처리.

현재 std-only 구현의 실행 로그는 [결과 디렉터리](results/2026-10-08-std/)에 있다.
`results/2026-10-08/`의 나머지 로그는 이전 구현과 원본 큐 검사의 기록이다.

## 기존 구현에서 별도로 확인한 것

원본 커밋의 `tests::static_cached`를 Miri로 실행하면 다음 위치에서 실패한다.

```text
src/buffer.rs:29: self.0.as_ptr() as *mut _
src/queue.rs:228: ...write(MaybeUninit::new(data))
Undefined Behavior: ... tag only grants SharedReadOnly permission ...
```

`&self`를 통해 얻은 일반 버퍼의 읽기 전용 포인터를 mutable raw pointer로 캐스팅한다고
공유 상태에서 쓰기가 허용되는 것은 아니다. 새 비교용 SPSC는 슬롯 자체를 `UnsafeCell`로 표현한다.
이것은 **생산자를 둘로 늘려 생기는 data race와는 별개의 기존 문제**다.
루트의 역사적 실험 소스는 수정하지 않았으며, 원본 전체가 Miri를 통과했다고 주장하지 않는다.

또한 원본은 남은 `MaybeUninit<T>`에 `drop_in_place()`를 호출하므로 내부 T의 Drop이 실행되지 않는다.
새 기준 구현은 `assume_init_drop()`을 사용하고 개별 값의 Drop 카운터로 확인한다.
이 두 차이 때문에 정상 벤치마크에는 새 SPSC 기준 구현을 사용했다.

원본 검사 재현(저장소 루트):

```sh
MIRIFLAGS='-Zmiri-strict-provenance' \
  cargo +nightly-2026-10-06 miri test --locked tests::static_cached -- --exact
```

## 전송 검사

```sh
cargo run --locked --release --bin delivery_check -- 100000 4
```

u64 상위 4비트는 생산자 ID, 하위 60비트는 `0..target`의 카운터다. 수신 총수만 세면
누락과 중복이 상쇄될 수 있으므로 각 카운터의 도착 여부도 기록한다. 정상 SPSC와 MPSC는
누락·중복 0이었다. atomic payload로 실행한 잘못된 다중 생산자 모델의 이번 결과는 다음과 같다.

| 생산자 | 수신 | 고유 값 | 누락 | 중복 |
| --- | ---: | ---: | ---: | ---: |
| 0 | 27432 | 26856 | 73144 | 576 |
| 1 | 28335 | 27281 | 72719 | 1054 |
| 2 | 28711 | 27749 | 72251 | 962 |
| 3 | 27849 | 27184 | 72816 | 665 |

[원본 출력](results/2026-10-08-std/delivery-check.log). 오류 모델의 수치는 실행 순서에 따라 달라진다.
실제 비원자 payload를 경쟁해서 쓰는 코드는 UB이므로 이 모델을 그 코드의 정확한 손실률이나 속도로 해석하지 않는다.

## 계측 점검과 성능 비교

```sh
cargo run --locked --release --bin queue_bench -- --items 3000000 --rounds 5
```

기존 CSV 20개 행과 새 CSV 30개 행의 환산을 확인했으며, 반올림 오차 외의 불일치는 없었다.
`백만 항목/초 = items / seconds / 1e6`, `ns/항목 = seconds * 1e9 / items`다.
예를 들어 기존 SPSC의 141.273 백만 항목/초와 7.078 ns/항목은 같은 측정의 역수 표현이다.
ns/항목은 총 경과 시간을 나눈 평균 비용이며 개별 항목의 지연 시간을 추적한 값은 아니다.

이전 코드는 `Instant::now()` 다음에 시작 barrier를 기다려 준비 지연을 포함할 수 있었다.
수정본은 모든 생산자의 준비 완료를 기다린 **뒤** 타이머와 시작 신호를 건다.
타이밍 변경만으로 구현 간 성능 차이가 없어지지는 않았다. 같은 스레드에서 push/pop을 번갈아
수행하는 대조군도 추가했다. 큐 알고리즘 자체는 변경하지 않았다.

각 케이스는 총 300만 u64를 처리한다. 2P/4P는 같은 총량을 나눈다. 할당 슬롯은 1024개이며
사용 가능한 슬롯은 SPSC 1023, MPSC 1024개다. 워밍업 후 순서를 회전하여 5회 측정했다.
컴파일·Miri·전송 검사와 동시에 측정하지 않았다. 아래는 중앙값과 전체 범위다.

| 실행 | 구현 | 생산자 | 백만 항목/초 | ns/항목 | ns/항목 범위 |
| --- | --- | ---: | ---: | ---: | ---: |
| 스레드 간 | SPSC cached/masked | 1 | 345.023 | 2.898 | 2.881–3.051 |
| 스레드 간 | MPSC sequence ring | 1 | 7.223 | 138.443 | 14.482–140.359 |
| 스레드 간 | MPSC sequence ring | 2 | 10.335 | 96.755 | 83.633–140.628 |
| 스레드 간 | MPSC sequence ring | 4 | 5.431 | 184.122 | 172.633–189.677 |
| 같은 스레드 | SPSC cached/masked | 1 | 415.728 | 2.405 | 2.395–2.429 |
| 같은 스레드 | MPSC sequence ring | 1 | 73.778 | 13.554 | 13.510–13.883 |

[30회 측정 CSV](results/2026-10-08-std/queue-bench.csv), [이전 CSV](results/2026-10-08/queue-bench.csv).
특히 MPSC 1P의 스레드 간 전송은 실행별 편차가 크다. 이 VM의 한 번의 중앙값을 고정적인 비용으로
보면 안 된다. 캐시 일관성·스케줄링·슬롯 프로토콜 중 어느 요인이 얼마나 기여했는지는 분리해 확정하지 않았다.

한 항목의 push+pop을 한 번의 전송으로 센다. 실패 재시도와 소비자 checksum, 시작 신호 전달은 포함한다.
할당·스레드 생성·준비 barrier·종료 join/Drop은 제외한다. 정확한 도착 여부를 기록하는 검사는 별도로 실행한다.
같은 스레드 대조군은 매 push 직후 pop하며, 스레드 간 전송의 버퍼 축적 패턴을 재현하지 않는다.

이 비교는 CAS 한 명령의 비용 측정이 아니다. 슬롯별 sequence, 메모리 배치, 공개/재사용 프로토콜도 다르다.
4생산자+1소비자는 이 VM의 약 4 CPU quota를 초과한다. 다른 환경에서는 다시 측정해야 한다.

## 고의적인 오류 검사

`lost_update`는 atomic payload로 두 생산자가 같은 자리를 고르는 상황을 강제한다.
두 번 성공했다고 생각했지만 tail은 한 번만 전진한다.

`broken_spsc`는 실제 비원자 쓰기를 수행하여 Miri의 data race 진단을 확인한다.
이 예상 실패는 정상 17개 테스트와 분리되며, `scripts/check-miri.sh`가 진단 내용까지 확인한다.
일반 실행은 종료 코드 2로 거부한다. 별도 `broken-demo` feature가 필요하다.

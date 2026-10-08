# 검증과 비교 실험

## 2026-10-08 실행 환경

- 원본 저장소 기준: `bfd96d016e434ec3c7914cef5ac3229c7eaae921`.
- 작업 브랜치: `blog/crossbeam-list-mpsc`.
- Debian 13, Linux 6.18.44, x86_64, KVM VM.
- 표시된 CPU: Intel Xeon Platinum 8370C @ 2.80GHz, vCPU 5개.
- cgroup CPU quota: `400000 100000` = 약 4 CPU 분량. 스레드 고정 없음.
- Native: rustc 1.99.0 (`b940084d7`, LLVM 23.1.1).
- Miri: nightly-2026-10-06, rustc 1.101.0-nightly (`ea137335b`, LLVM 23.1.3).
- Epoch dependency: `099d0469efcfacb32527bd9451a4fb62586ae537`, 자체 collector 사용.

## 검증 결과

| 검사 | 결과 |
| --- | --- |
| 기존 루트 `cargo test --locked` | 기존 테스트 8개 통과 |
| 새 패키지 native tests | unit 2개 + integration 12개 = 14개 통과 |
| 새 패키지 Miri | 같은 14개 통과 |
| `list_walkthrough` | native/Miri 모두 할당 2, 회수 예약 2, 실제 소멸 2 |
| `skipmap_leak` | 원본/clear 모두 `missing=[6]`, clear+cleanup은 `missing=[]` |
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
- private collector를 사용하며 다른 collector의 Guard는 거부.
- MPSC 4생산자, 작은/큰 버퍼, 모든 ID의 누락·중복 및 생산자별 순서 검사.
- full일 때 값 반환, wraparound, ZST, 남은 비-Copy 값과 핸들의 파괴 순서.
- 먼저 예약한 생산자가 멈추고 뒤 생산자가 공개했을 때 `Pending` 처리.

실행 로그는 [결과 디렉터리](../results/2026-10-08/)에 있다.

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

## 정상 구현 사이의 성능 비교

```sh
cd labs/concurrency
cargo run --locked --release --bin queue_bench -- --items 3000000 --rounds 5
```

각 케이스마다 **총 300만 u64**를 소비자 한 명에게 넘긴다. 2P/4P는 동일 총량을 생산자에게 나눠 준다.
할당 슬롯은 1024개다. SPSC의 usable capacity는 1023, MPSC는 1024이며 CSV에 기록했다.
케이스별 워밍업 후 5회 측정하고 실행 순서를 회전시켰다. 아래 값은 중앙값이다.
최종 측정은 컴파일·Miri 검사와 동시에 실행하지 않았다.

| 구현 | 생산자 | 백만 항목/초 | ns/항목 | 관측 ns/항목 범위 |
| --- | ---: | ---: | ---: | ---: |
| SPSC cached/masked | 1 | 141.273 | 7.078 | 5.330–8.402 |
| MPSC sequence ring | 1 | 7.402 | 135.103 | 128.792–136.159 |
| MPSC sequence ring | 2 | 6.723 | 148.743 | 123.728–153.130 |
| MPSC sequence ring | 4 | 5.911 | 169.186 | 168.060–175.810 |

[20회 원본 측정 CSV](../results/2026-10-08/queue-bench.csv).

한 항목의 생산부터 소비까지를 1회로 센다. push/pop을 각각 1회로 세는 ops/sec가 아니다.
측정에는 시작 barrier, 실패 시 재시도, consumer checksum 비용이 들어간다.
할당, 스레드 생성, 종료 join/Drop은 측정 구간 밖이다. checksum은 간단한 실행 확인이고,
정확한 중복·누락 검사는 별도 correctness 테스트의 seen 배열로 수행한다.

이 수치는 CAS 한 명령의 비용을 분리해서 측정한 것이 아니다. 슬롯별 sequence, 메모리 배치,
공개/재사용 프로토콜, 경합, 스케줄링까지 함께 바뀐다. 동일 슬롯 수라도 MPSC의 메타데이터 때문에
메모리 사용량은 더 많다. 특히 4생산자+1소비자는 이 VM의 CPU quota보다 실행 스레드가 많다.
따라서 이 결과를 모든 MPSC의 일반적인 비용이나 독자 PC에서의 수치로 단정하지 않는다.
블로그 게시 전 실제 사용할 머신에서 다시 측정할 수 있게 코드와 CSV를 함께 남긴다.

## 잘못된 SPSC는 어떻게 비교하나

`lost_update`는 payload도 atomic으로 만들어 UB 없이 두 생산자가 같은 자리를 고르는 상황을 강제한다.
두 번 성공했다고 생각했지만 tail은 한 번만 전진한다. 살아남는 값은 스케줄에 따라 11 또는 22다.

`broken_spsc`는 같은 구조에서 실제 비원자 쓰기를 수행해 Miri의 data race 진단을 확인한다.
일반 실행에서는 종료 코드 2로 거부한다. 별도 `broken-demo` feature가 필요하다.
이 실패는 정상 14개 테스트와 섞지 않고 `scripts/check-miri.sh`가 진단 내용까지 확인한다.

UB 실행은 속도 기준으로 쓰지 않는다. 정상 SPSC 1P와 MPSC 1P의 비교로 확장 설계의 비용을 보고,
MPSC 2P/4P로 경합에 따른 변화를 본다.

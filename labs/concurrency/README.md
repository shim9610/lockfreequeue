# Crossbeam을 읽고 MPSC까지 만들어 보는 실험

블로그 시리즈를 위한 별도 실험 패키지다. 기존 루트의 SPSC/C 벤치마크는 그대로 보존한다.
이 브랜치는 글과 예제를 함께 검토한 뒤 게시 시점에 맞춰 병합한다.

## 읽는 순서

1. [스킵 리스트 설명자료](docs/01-skip-list.md): 먼저 자료구조 자체를 이해한다.
2. [Crossbeam과 연결 리스트 예제](docs/02-list-lifetime.md): CAS, 참조 수, Guard, 지연 회수.
3. [SPSC에서 MPSC로](docs/03-mpsc.md): 고정 버퍼에서 예약과 공개를 분리한다.
4. [실험 방법과 결과](docs/04-validation.md): 정상 구현의 검증·측정과 잘못된 구현의 오류 재현.

시리즈의 도입은 Crossbeam 소개 → 사용 중 누수 발견 → 업스트림 수정을 위해 내부를 공부한 과정이다.
그 뒤 작은 연결 리스트를 직접 만들어 메커니즘을 설명하고, 기존 SPSC 글의 MPSC 확장으로 이어간다.
이 문서들은 설명자료/실험 노트이며, 완성된 블로그 원고는 아니다.

## 실행

Rust 1.99.0 및 nightly-2026-10-06에서 확인한다. 독립 `[workspace]`와 lockfile을 사용한다.
`crossbeam-epoch`는 조사에 사용한 Crossbeam 커밋에 고정했다. Cargo 캐시를 수정하지 않는다.

저장소 루트에서:

```sh
cargo test --locked                         # 기존 SPSC 8개
cd labs/concurrency
cargo test --locked                        # 새 예제 정확성 검사
cargo run --locked --bin list_walkthrough  # mark/unlink/retire/finalize 관찰
cargo run --locked --bin lost_update       # 안전하게 재현한 생산자 간 덮어쓰기
cargo run --locked --release --bin queue_bench -- --items 1000000 --rounds 5
```

실제 upstream 누수 재현은 별도 프로세스로 실행한다. **아래 첫 두 명령의 실패는 예상한 결과**다.

```sh
cargo run --locked --release --bin skipmap_leak
cargo run --locked --release --bin skipmap_leak -- --clear
cargo run --locked --release --bin skipmap_leak -- --clear --cleanup
```

이 환경에서는 첫 두 경우 `missing=[6]`, 마지막은 `missing=[]`이다.
고정된 upstream 소스를 사용한다. 누락 여부와 우회 전후를 비교하며 숫자 6을 다른 환경의 필수 조건으로 삼지 않는다.
전체 명령과 출력을 자동 확인하려면 `bash scripts/check-repro.sh`를 실행한다.

```sh
rustup toolchain install nightly-2026-10-06 --profile minimal --component miri,rust-src
bash scripts/check.sh
bash scripts/check-miri.sh
```

Miri 스크립트는 정상 예제의 통과와, 고의로 잘못 만든 SPSC의 **data race 검출 실패**를 각각 확인한다.
`broken_spsc`는 native 실행을 거부하고 Miri 안에서만 잘못된 메모리 접근을 수행한다.
잘못된 구현의 실행 시간을 성능 비교에 넣지 않는다.

## 코드 지도

| 파일 | 역할 |
| --- | --- |
| `src/list.rs` | head CAS, 삭제 표시, 참조 수, private collector, Guard |
| `src/bin/list_walkthrough.rs` | 할당·회수 예약·실제 소멸 카운터 출력 |
| `src/bin/skipmap_leak.rs` | 이슈 #1343의 독립 9회 삽입 재현 |
| `src/spsc.rs` | 기존 cached/masked 구조를 바탕으로 한 비교용 SPSC |
| `src/mpsc.rs` | 고정 용량 MPSC, CAS 예약 + 슬롯 sequence 공개 |
| `src/bin/lost_update.rs` | atomic payload로 UB 없이 강제한 lost update |
| `src/bin/broken_spsc.rs` | 실제 비원자 payload 충돌: Miri expected failure |
| `src/bin/queue_bench.rs` | SPSC 1P / MPSC 1P·2P·4P의 동일 총량 전송 |
| `tests/correctness.rs` | FIFO, 누락·중복, 비-Copy 값의 소멸, 동시 접근 |

큐 전체는 핸들의 `Arc`로 유지하지만 push/pop마다 Arc를 복제하지 않는다.
MPSC에는 노드별 참조 카운트나 epoch가 없다. 이 MPSC의 진행 보장과 `Pending`의 의미는
[구현 설명](docs/03-mpsc.md)에 적었다. CAS를 쓴다는 이유만으로 전체 알고리즘이 락프리라고 부르지 않는다.

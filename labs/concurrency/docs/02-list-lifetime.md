# Crossbeam과 작은 연결 리스트

Crossbeam은 Rust의 동시성 도구 모음이다. 채널, 큐, work-stealing deque, epoch 메모리 회수,
스킵 리스트 등을 제공한다. 모든 기능을 하나의 락프리 자료구조라고 묶어 부르지는 않는다.

- 재현 이슈: <https://github.com/crossbeam-rs/crossbeam/issues/1343>
- Drop 수정 제안: <https://github.com/crossbeam-rs/crossbeam/pull/1344>
- 조사 기준 커밋: `099d0469efcfacb32527bd9451a4fb62586ae537`

위 링크의 병합/리뷰 상태는 포스팅 시점에 다시 확인한다. 이 예제는 SkipMap 버그의 수정본이 아니라,
조사 중 배운 메커니즘을 훨씬 작은 자료구조로 확인하는 별도 코드다.

실제 누수 자체의 독립 재현은 `src/bin/skipmap_leak.rs`다. skiplist와 epoch를 같은 git 커밋에서
해석하므로 `flush()`가 다른 collector 사본을 향하는 의존성 혼합을 피한다.
`scripts/check-repro.sh`는 원본의 소멸 누락과 `--clear --cleanup` 우회책을 별도 프로세스로 비교한다.

## 코드의 범위

`List<T>`는 앞에 삽입하고, 관찰한 첫 노드를 삭제 표시하고, 삭제된 앞부분을 물리적으로 분리한다.
정렬, 임의 위치 삭제, 여러 층은 구현하지 않는다. `clear()`는 head를 null로 교체해서 체인을 분리한다.
Crossbeam SkipList의 100개 단위 재고정 clear 알고리즘과는 다르다.

```text
List.head → A → B → null
```

`Node.next`는 `crossbeam_epoch::Atomic<Node<T>>`다. `Owned`로 할당하고, CAS에 성공하면 공유한다.
실패하면 소유한 `Owned`를 돌려받아 다음 포인터를 고치고 재시도한다. 공유된 노드의 next는 변경하지 않는다.
CAS 성공은 포인터 한 곳의 변경을 원자적으로 수행한다는 뜻이지, 앞선 load부터 스레드 개입이 없다는 뜻은 아니다.

## 참조 수가 세는 것

각 연결된 노드에는 구조적 참조 1개가 있다. head가 가리키든 앞 노드가 가리키든 하나다.
앞에 노드를 넣거나 빼면 그 참조의 담당 연결이 바뀐다. 삭제된 노드 안에 남은 stale next 비트는
더 이상 live list의 소유 연결로 세지 않는다. `Entry`를 얻거나 복제하면 해당 노드에 참조를 추가한다.

```text
linked A + Entry(A)   refs = 2
unlink A             refs = 1
drop Entry(A)        refs = 0 → epoch에 회수 예약
```

Crossbeam의 여러 층에서 오는 연결 참조를 이 예제에서는 단일 층으로 줄인 것이다.
이 구조의 목록 읽기만 구현한다면 참조 카운트 없이 epoch만으로도 가능하다.
여기서는 Guard보다 오래 유지할 수 있는 `Entry`를 구현해서 두 장치의 역할 차이를 드러낸다.
이미 0이 된 참조 수는 다시 증가시키지 않는다. 그렇지 않으면 회수 예약된 노드를 부활시키게 된다.

## Guard가 보호하는 것

```rust
let local = list.register();
let guard = local.pin();             // 먼저 pin
let borrowed = list.iter(&guard).next(); // 그 뒤 포인터 load와 역참조
```

이 읽기는 노드의 참조 카운트를 증가시키지 않는다. pin은 해당 collector에 참여한 스레드의
보호 구간을 알린다. 구조적 참조와 Entry가 사라져 refs가 0이 되어도,
이미 포인터를 읽은 보호 구간이 남아 있으면 실제 해제는 지연된다.

`Guard`는 자동으로 노드별 참조 수를 세는 객체가 아니다. `Entry`는 노드 자체를 유지하고,
Guard는 해당 epoch 보호 구간에서 읽은 주소의 지연 회수를 보장한다.
Entry는 값만 노출하고, 오래된 next를 Guard 없이 순회하는 기능은 노출하지 않는다.

같은 collector로 pin해야 한다. 예제는 foreign guard를 거부하며, 테스트마다 private collector를 사용한다.
다른 테스트의 활성 guard 때문에 소멸 시점이 뒤섞이지 않도록 하기 위해서다.

## 실행으로 확인

```sh
cargo run --locked --bin list_walkthrough
```

카운터의 순서는 `(할당, 회수 예약, 실제 소멸)`이다.

```text
linked: ["A", "B"]
marked A; visible: ["B"]
unlinked A; Entry still reads A; counts=(2, 0, 0)
Entry released; Guard still reads A; counts=(2, 1, 0)
clear detached B too; pinned counts=(2, 2, 0)
collector drained: (2, 2, 2)
```

삭제 표시 후에도 연결은 남는다. 연결을 끊어도 Entry가 있으면 회수 예약조차 하지 않는다.
Entry를 내려놓아 refs가 0이 되어도 Guard가 읽고 있으면 소멸자는 아직 실행되지 않는다.
이 차이를 같은 A 노드로 관찰한다.

`flush()`는 로컬의 지연 작업을 넘기고 회수를 진행할 기회를 주지만, 살아 있는 보호를 무시하지 않는다.
별도 청소 스레드를 만들지 않는다. 예제 마지막은 guard, local handle, list/collector가 모두 끝나는
격리된 상황이며, 일반적인 `clear()` 직후 즉시 소멸한다는 계약을 주장하지 않는다.

## 이번 누수와의 관계

upstream 재현은 층별 연결 중 상위층의 참조가 남아 refs가 0이 되지 않은 경우였다.
회수가 예약되지 않았으므로 flush만 반복해서 해결되지 않았다.
맵 파괴 때 연결된 모든 층을 빠짐없이 방문하고 각 노드를 한 번 해제하는 수정이 PR의 내용이다.
이 예제의 단일 체인에서는 여러 층에만 남는 동일한 누수 모양까지 재현하지 않는다.

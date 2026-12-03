use std::cell::Cell;
use std::time::Duration;

tokio::task_local! {
    static SPENT: Cell<u64>;
}

pub async fn measured<F: Future>(work: F) -> (F::Output, Duration) {
    SPENT
        .scope(Cell::new(0), async move {
            let out = work.await;
            let spent = SPENT.try_with(Cell::get).unwrap_or(0);
            (out, Duration::from_nanos(spent))
        })
        .await
}

pub(crate) fn add(elapsed: Duration) {
    let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
    let _ = SPENT.try_with(|spent| spent.set(spent.get().saturating_add(nanos)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn store_time_adds_up_inside_a_measured_task_only() {
        add(Duration::from_secs(5));
        let ((), spent) = measured(async {
            add(Duration::from_millis(3));
            add(Duration::from_millis(4));
        })
        .await;
        assert_eq!(spent, Duration::from_millis(7));
        let ((), nested) = measured(async {
            add(Duration::from_millis(2));
            let ((), inner) = measured(async { add(Duration::from_millis(9)) }).await;
            assert_eq!(inner, Duration::from_millis(9));
        })
        .await;
        assert_eq!(nested, Duration::from_millis(2));
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use tokio::io::{AsyncReadExt, Repeat};
use tokio::time::Instant;

use super::*;

const FREE: usize = 1024;

fn budget(shared: &Arc<Semaphore>, limit: usize) -> Arc<InboundBudget> {
    let budget = Arc::new(InboundBudget::new(shared.clone(), FREE));
    budget.set_limit(limit);
    budget
}

fn endless(budget: &Arc<InboundBudget>) -> LimitedRead<Repeat> {
    LimitedRead::new(
        tokio::io::repeat(1),
        budget.clone(),
        Arc::new(Activity::new()),
    )
}

async fn read_bytes(reader: &mut LimitedRead<Repeat>, mut count: usize) -> io::Result<()> {
    let mut chunk = [0_u8; 4096];
    while count > 0 {
        let size = count.min(chunk.len());
        reader.read_exact(&mut chunk[..size]).await?;
        count -= size;
    }
    Ok(())
}

#[tokio::test]
async fn reads_stop_at_the_limit_and_resume_after_release() {
    let shared = Arc::new(Semaphore::new(0));
    let budget = budget(&shared, FREE);
    let mut reader = endless(&budget);
    read_bytes(&mut reader, FREE).await.unwrap();
    let error = read_bytes(&mut reader, 1).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    budget.release();
    read_bytes(&mut reader, FREE).await.unwrap();
}

#[tokio::test]
async fn bytes_beyond_the_free_allowance_are_reserved_and_returned_on_release() {
    const TOTAL: usize = 1024 * 1024;
    let shared = Arc::new(Semaphore::new(TOTAL));
    let budget = budget(&shared, FREE + 100_000);
    let mut reader = endless(&budget);
    read_bytes(&mut reader, FREE + 100_000).await.unwrap();
    assert_eq!(budget.reserved(), 100_000);
    assert_eq!(shared.available_permits(), TOTAL - 100_000);
    let error = read_bytes(&mut reader, 1).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    budget.release();
    assert_eq!(shared.available_permits(), TOTAL);
}

#[tokio::test(start_paused = true)]
async fn a_socket_that_cannot_reserve_budget_fails_after_the_wait() {
    let shared = Arc::new(Semaphore::new(BUDGET_CHUNK));
    let holder = budget(&shared, FREE + 2 * BUDGET_CHUNK);
    read_bytes(&mut endless(&holder), FREE + BUDGET_CHUNK)
        .await
        .unwrap();
    assert_eq!(shared.available_permits(), 0);

    let blocked = budget(&shared, FREE + 2 * BUDGET_CHUNK);
    let mut reader = endless(&blocked);
    let started = Instant::now();
    let error = read_bytes(&mut reader, FREE + 1).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(started.elapsed() >= BUDGET_WAIT);
    assert_eq!(blocked.reserved(), 0);
    holder.release();
    assert_eq!(shared.available_permits(), BUDGET_CHUNK);
}

#[tokio::test(start_paused = true)]
async fn a_waiting_socket_continues_once_another_releases() {
    let shared = Arc::new(Semaphore::new(BUDGET_CHUNK));
    let holder = budget(&shared, FREE + BUDGET_CHUNK);
    read_bytes(&mut endless(&holder), FREE + BUDGET_CHUNK)
        .await
        .unwrap();
    let waiting = budget(&shared, FREE + BUDGET_CHUNK);
    let mut reader = endless(&waiting);
    let read = tokio::spawn(async move { read_bytes(&mut reader, FREE + BUDGET_CHUNK).await });
    tokio::time::sleep(BUDGET_WAIT / 2).await;
    holder.release();
    read.await.unwrap().unwrap();
    assert_eq!(waiting.reserved(), BUDGET_CHUNK);
}

#[tokio::test(start_paused = true)]
async fn many_sockets_with_large_messages_never_hold_more_than_the_budget() {
    const BUDGET: usize = 3 * BUDGET_CHUNK;
    const SOCKETS: usize = 16;
    let shared = Arc::new(Semaphore::new(BUDGET));
    let budgets: Vec<_> = (0..SOCKETS)
        .map(|_| budget(&shared, FREE + 2 * BUDGET_CHUNK))
        .collect();
    let tasks: Vec<_> = budgets
        .iter()
        .map(|own| {
            let own = own.clone();
            let all = budgets.clone();
            tokio::spawn(async move {
                let mut reader = endless(&own);
                let mut chunk = [0_u8; 4096];
                let outcome = loop {
                    if let Err(error) = reader.read(&mut chunk).await {
                        break error.kind();
                    }
                    assert!(own.charged() <= own.reserved());
                    let charged: usize = all.iter().map(|budget| budget.charged()).sum();
                    assert!(
                        charged <= BUDGET,
                        "{charged} bytes held over a {BUDGET} budget"
                    );
                };
                own.release();
                outcome
            })
        })
        .collect();
    let mut completed = 0;
    for task in tasks {
        let outcome = task.await.unwrap();
        assert!(matches!(
            outcome,
            io::ErrorKind::InvalidData | io::ErrorKind::TimedOut
        ));
        completed += usize::from(outcome == io::ErrorKind::InvalidData);
    }
    assert!(completed > 0);
    assert_eq!(shared.available_permits(), BUDGET);
}

//! The round-trip time of a live SSH connection, measured while it works.

use std::future::Future;
use std::time::Duration;

use russh::client;
use tokio::time::{sleep, Instant};

use super::handler::SshHandler;
use super::params::KeepaliveConfig;

/// The wait between a measure's reply and the next ping.
const LATENCY_INTERVAL: Duration = Duration::from_secs(5);

/// Runs `work`, reporting the connection's round-trip time meanwhile: at once,
/// then every 5 s. With keepalive disabled, only runs `work`.
pub(crate) async fn while_reporting_latency<Output>(
    handle: &client::Handle<SshHandler>,
    keepalive: KeepaliveConfig,
    report: impl Fn(Duration),
    work: impl Future<Output = Output>,
) -> Output {
    if keepalive.interval.is_none() {
        return work.await;
    }
    // `send_ping` also succeeds when the connection ends while it waits.
    let ping = || async { handle.send_ping().await.is_ok() && !handle.is_closed() };
    report_while(LATENCY_INTERVAL, ping, report, work).await
}

/// Runs `work`; meanwhile, `interval` after each answered `ping`, sends the
/// next one and reports how long it took. A failed ping ends the measuring,
/// never `work`.
async fn report_while<Output, Reply: Future<Output = bool>>(
    interval: Duration,
    ping: impl Fn() -> Reply,
    report: impl Fn(Duration),
    work: impl Future<Output = Output>,
) -> Output {
    let measure = async {
        report_rounds(interval, ping, report).await;
        std::future::pending().await
    };
    tokio::select! {
        biased;
        output = work => output,
        output = measure => output,
    }
}

async fn report_rounds<Reply: Future<Output = bool>>(
    interval: Duration,
    ping: impl Fn() -> Reply,
    report: impl Fn(Duration),
) {
    loop {
        let sent = Instant::now();
        if !ping().await {
            return;
        }
        report(sent.elapsed());
        sleep(interval).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::sync::mpsc;
    use tokio::time::timeout;

    use super::*;

    const SHORT: Duration = Duration::from_millis(1);
    const LONG_ENOUGH_FOR_MANY_ROUNDS: Duration = Duration::from_millis(50);

    /// How many pings and reports `ping_outcome` leads to while some work runs.
    async fn count_pings_and_reports<Reply: Future<Output = bool>>(
        ping_outcome: impl Fn() -> Reply,
    ) -> (usize, usize) {
        let (pings, reports) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let ping = || {
            pings.fetch_add(1, Ordering::SeqCst);
            ping_outcome()
        };
        let report = |_| {
            reports.fetch_add(1, Ordering::SeqCst);
        };
        let work = sleep(LONG_ENOUGH_FOR_MANY_ROUNDS);
        report_while(SHORT, ping, report, work).await;
        (pings.into_inner(), reports.into_inner())
    }

    #[tokio::test]
    async fn each_answered_ping_is_reported_round_after_round() {
        let (report_tx, mut reports) = mpsc::unbounded_channel();
        let reply_time = Duration::from_millis(5);
        let ping = || async {
            sleep(reply_time).await;
            true
        };
        let report = |latency| report_tx.send(latency).unwrap();
        let three_reports = async {
            for _ in 0..3 {
                assert!(reports.recv().await.unwrap() >= reply_time);
            }
        };

        let work = timeout(Duration::from_secs(5), three_reports);
        let outcome = report_while(SHORT, ping, report, work).await;

        assert!(outcome.is_ok(), "expected three reports");
    }

    #[tokio::test]
    async fn an_unanswered_ping_is_never_followed_by_a_second_one() {
        let counts = count_pings_and_reports(std::future::pending::<bool>).await;
        assert_eq!(counts, (1, 0));
    }

    #[tokio::test]
    async fn a_failed_ping_reports_nothing_and_stops_measuring() {
        let counts = count_pings_and_reports(|| async { false }).await;
        assert_eq!(counts, (1, 0));
    }

    #[tokio::test]
    async fn the_result_of_the_work_is_returned() {
        let ping = || async { true };
        let work = async {
            sleep(SHORT).await;
            "done"
        };
        assert_eq!(report_while(SHORT, ping, |_| {}, work).await, "done");
    }
}
